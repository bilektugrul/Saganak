package dev.saganak.desktop

import androidx.compose.ui.window.Notification
import androidx.compose.ui.window.TrayState
import androidx.sqlite.driver.bundled.BundledSQLiteDriver
import dev.saganak.core.DownloadController
import dev.saganak.core.DownloadNotifier
import dev.saganak.core.Logger
import dev.saganak.core.NetworkMonitor
import dev.saganak.core.Platform
import dev.saganak.core.Scheduler
import dev.saganak.core.StatsRecorder
import dev.saganak.core.errorText
import dev.saganak.core.str
import dev.saganak.data.DownloadDb
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadRepository
import dev.saganak.data.ErrorKind
import dev.saganak.data.LogDb
import dev.saganak.data.LogLevel
import dev.saganak.data.Prefs
import dev.saganak.data.PropertiesStore
import dev.saganak.data.StatsDb
import dev.saganak.data.StorageKind
import dev.saganak.engine.Ffmpeg
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.storage.DownloadTarget
import dev.saganak.storage.FileTarget
import dev.saganak.storage.Storage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.File
import java.net.NetworkInterface
import java.util.concurrent.ConcurrentHashMap

const val APP_VERSION = "0.2.0"

object Dirs {
    private val home = File(System.getProperty("user.home"))
    private val os = System.getProperty("os.name").lowercase()

    /** `-Dsaganak.data=…` ile değiştirilebilir (denemeler için). */
    val data: File = (System.getProperty("saganak.data")?.let(::File) ?: when {
        os.startsWith("windows") -> File(System.getenv("APPDATA") ?: home.path, "Saganak")
        os.startsWith("mac") -> File(home, "Library/Application Support/Saganak")
        else -> File(System.getenv("XDG_DATA_HOME") ?: "$home/.local/share", "saganak")
    })

    val downloads = File(home, "Downloads")
}

/** Masaüstü uygulamasının bütün servisleri. */
class DesktopApp(val dataDir: File = Dirs.data, downloadsDir: File = Dirs.downloads) {

    init {
        dataDir.mkdirs()
    }

    private fun file(name: String) = File(dataDir, name).path

    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    val store = PropertiesStore(File(dataDir, "settings.properties"))
    val prefs = Prefs(store)
    val platform = DesktopPlatform(dataDir)
    val repository = DownloadRepository(DownloadDb(BundledSQLiteDriver(), file("downloads.db")))
    val storage = DesktopStorage(dataDir, downloadsDir)
    val network = DesktopNetworkMonitor(scope)
    val scheduler = DesktopScheduler(scope)
    val trayState = TrayState()
    val notifier = DesktopNotifier(trayState)
    val stats = StatsRecorder(StatsDb(BundledSQLiteDriver(), file("stats.db")))
    val logger = Logger(platform, LogDb(BundledSQLiteDriver(), file("logs.db")), prefs)
    val controller = DownloadController(platform, repository, prefs, storage, network, scheduler, notifier, stats, logger)

    init {
        scheduler.onFire = controller::onScheduleFired
    }
}

class DesktopPlatform(dataDir: File) : Platform {
    override val appVersion = APP_VERSION
    override val systemInfo =
        "${System.getProperty("os.name")} ${System.getProperty("os.version")} (${System.getProperty("os.arch")}) · Java ${System.getProperty("java.version")}"
    override val cacheDir = File(dataDir, "cache")
    override val debug = System.getProperty("saganak.debug") != null
    override val ffmpeg: File? by lazy { Ffmpeg.find(System.getProperty("saganak.ffmpeg")) }

    override fun debugLog(level: LogLevel, message: String, error: Throwable?) {
        System.err.println("[${level.name}] $message")
        error?.printStackTrace()
    }
}

class DesktopStorage(private val dataDir: File, private val downloadsDir: File) : Storage {

    fun defaultDir(hidden: Boolean) = File(downloadsDir, if (hidden) ".$APP_FOLDER" else APP_FOLDER)

    private fun vaultDir() = File(dataDir, "vault")

    fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String? = when (kind) {
        StorageKind.DEFAULT -> defaultDir(hideDefault).absolutePath
        StorageKind.PATH, StorageKind.SAF -> configured ?: defaultDir(hideDefault).absolutePath
        StorageKind.VAULT -> vaultDir().absolutePath
    }

    override fun target(item: DownloadItem): DownloadTarget {
        val base = File(item.dirRef ?: resolveDirRef(item.storageKind, null, false)!!)
        return FileTarget(if (item.subDir.isNullOrBlank()) base else File(base, item.subDir!!))
    }

    fun describe(kind: StorageKind, dirRef: String?): String =
        if (kind == StorageKind.VAULT) str(Res.string.location_vault) else dirRef ?: "—"

    private companion object {
        const val APP_FOLDER = "Sağanak"
    }
}

/** Masaüstünde ağ değişikliği bildirimi yok; arayüzler birkaç saniyede bir yoklanır. Kotalı bağlantı ayrımı yapılmaz. */
class DesktopNetworkMonitor(scope: CoroutineScope) : NetworkMonitor {

    private val _state = MutableStateFlow(read())
    override val state: StateFlow<NetworkMonitor.State> = _state.asStateFlow()

    init {
        scope.launch(Dispatchers.IO) {
            while (isActive) {
                delay(5_000)
                _state.value = read()
            }
        }
    }

    private fun read(): NetworkMonitor.State {
        val connected = runCatching {
            NetworkInterface.networkInterfaces().anyMatch { it.isUp && !it.isLoopback && it.inetAddresses().findAny().isPresent }
        }.getOrDefault(true)
        return NetworkMonitor.State(connected = connected, unmetered = true)
    }
}

/** Zamanlanmış indirmeler uygulama açıkken sayılır; açılışta [DownloadController.rescheduleAlarms] kaçanları başlatır. */
class DesktopScheduler(private val scope: CoroutineScope) : Scheduler {

    var onFire: (Long) -> Unit = {}
    private val jobs = ConcurrentHashMap<Long, Job>()

    override fun schedule(id: Long, atMillis: Long) {
        val job = scope.launch {
            delay((atMillis - System.currentTimeMillis()).coerceAtLeast(0))
            jobs.remove(id, coroutineContext[Job])
            onFire(id)
        }
        jobs.put(id, job)?.cancel()
    }

    override fun cancel(id: Long) {
        jobs.remove(id)?.cancel()
    }
}

class DesktopNotifier(private val tray: TrayState) : DownloadNotifier {

    override fun completed(item: DownloadItem) {
        val text = if (item.errorKind == ErrorKind.CHECKSUM_MISMATCH) str(Res.string.notif_checksum_mismatch)
        else str(Res.string.notif_completed, Format.bytes(item.totalBytes))
        tray.sendNotification(Notification(item.fileName, text, Notification.Type.Info))
    }

    override fun failed(item: DownloadItem) {
        tray.sendNotification(Notification(item.fileName, str(errorText(item.errorKind)), Notification.Type.Error))
    }

    override fun reviewNeeded(item: DownloadItem, missing: Int) {
        tray.sendNotification(Notification(item.fileName, str(Res.string.notif_review, missing), Notification.Type.Warning))
    }

    override fun resumeNeeded(timeout: Boolean) = Unit

    override fun cancel(id: Long) = Unit
}
