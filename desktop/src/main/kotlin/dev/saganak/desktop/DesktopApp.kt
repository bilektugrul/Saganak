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
import dev.saganak.data.NetType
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
import java.util.concurrent.TimeUnit

const val APP_VERSION = "0.3.0"

object Dirs {
    private val home = File(System.getProperty("user.home"))
    private val os = System.getProperty("os.name").lowercase()

    /** Can be changed with `-Dsaganak.data=…` (for trials). */
    val data: File = (System.getProperty("saganak.data")?.let(::File) ?: when {
        os.startsWith("windows") -> File(System.getenv("APPDATA") ?: home.path, "Saganak")
        os.startsWith("mac") -> File(home, "Library/Application Support/Saganak")
        else -> File(System.getenv("XDG_DATA_HOME") ?: "$home/.local/share", "saganak")
    })

    val downloads = File(home, "Downloads")
}

/** All services of the desktop app. */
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

/**
 * On desktop there's no network change notification; interfaces are polled every few seconds. On Windows the
 * connection's type and whether it's metered are asked from the system; this query is slow, so it runs only when
 * interfaces change and once a minute. On other systems the type is unknown and the connection counts as unmetered.
 */
class DesktopNetworkMonitor(scope: CoroutineScope) : NetworkMonitor {

    private val _state = MutableStateFlow(NetworkMonitor.State(connected = true, unmetered = true))
    override val state: StateFlow<NetworkMonitor.State> = _state.asStateFlow()
    private val windows = System.getProperty("os.name").orEmpty().startsWith("Windows")
    private var interfaces: String? = null
    private var queriedAt = 0L
    private var profile: Pair<NetType?, Boolean> = null to true

    init {
        scope.launch(Dispatchers.IO) {
            while (isActive) {
                _state.value = read()
                delay(5_000)
            }
        }
    }

    private fun read(): NetworkMonitor.State {
        val now = runCatching {
            NetworkInterface.networkInterfaces()
                .filter { it.isUp && !it.isLoopback && it.inetAddresses().findAny().isPresent }
                .map { it.name }.toList().sorted().joinToString(",")
        }.getOrNull()
        val connected = now?.isNotEmpty() ?: true
        if (windows && connected && (now != interfaces || System.currentTimeMillis() - queriedAt > 60_000)) {
            queryWindows()?.let { profile = it }
            queriedAt = System.currentTimeMillis()
        }
        interfaces = now
        return NetworkMonitor.State(connected = connected, unmetered = profile.second, type = profile.first)
    }

    /** The type of the connection to the internet and whether it's unmetered; null if the query fails. */
    private fun queryWindows(): Pair<NetType?, Boolean>? = runCatching {
        val process = ProcessBuilder("powershell.exe", "-NoProfile", "-NonInteractive", "-Command", PROFILE_QUERY)
            .redirectErrorStream(true).start()
        val out = process.inputStream.bufferedReader().readText().trim()
        if (!process.waitFor(15, TimeUnit.SECONDS)) process.destroy()
        val parts = out.split(' ')
        val iana = parts.getOrNull(0)?.toIntOrNull() ?: return@runCatching null
        val cost = parts.getOrNull(1)?.toIntOrNull() ?: 0
        val type = when (iana) {
            6 -> NetType.WIRED
            71 -> NetType.WIFI
            243, 244 -> NetType.CELLULAR
            else -> null
        }
        // NetworkCostType: 1 unrestricted, 2 fixed cap, 3 pay as you go; 0 unknown.
        type to (cost != 2 && cost != 3)
    }.getOrNull()

    private companion object {
        const val PROFILE_QUERY =
            "\$p=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime]::GetInternetConnectionProfile();" +
                "if (\$p) { '{0} {1}' -f \$p.NetworkAdapter.IanaInterfaceType, [int]\$p.GetConnectionCost().NetworkCostType }"
    }
}

/** Scheduled downloads count while the app is open; at launch [DownloadController.rescheduleAlarms] starts missed ones. */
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
