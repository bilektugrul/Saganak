package dev.saganak

import dev.saganak.resources.*
import dev.saganak.resources.Res
import android.app.Application
import android.content.Context
import android.os.Build
import dev.saganak.core.Logger
import dev.saganak.data.LogCategory
import dev.saganak.data.LogLevel
import dev.saganak.core.DownloadController
import dev.saganak.core.AlarmScheduler
import dev.saganak.core.AndroidNetworkMonitor
import dev.saganak.core.AndroidPlatform
import dev.saganak.core.AndroidHost
import dev.saganak.core.PythonFiles
import dev.saganak.core.ffi.CoreConfig
import dev.saganak.data.Prefs
import dev.saganak.data.SharedPrefsStore
import dev.saganak.service.LinkReceiverService
import dev.saganak.service.Notifier
import dev.saganak.ui.AddRequest
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.updateAndGet
import kotlinx.coroutines.launch
import dev.saganak.storage.StorageManager
import java.io.File

class SaganakApp : Application() {

    override fun onCreate() {
        super.onCreate()
        logger.log(
            LogLevel.INFO, LogCategory.SYSTEM, Res.string.log_app_started,
            BuildConfig.VERSION_NAME, Build.VERSION.RELEASE, "${Build.MANUFACTURER} ${Build.MODEL}",
        )
        MainScope().launch {
            prefs.settings.map { it.receiveLinks }.distinctUntilChanged().collect { LinkReceiverService.sync(this@SaganakApp) }
        }
    }

    /** Links from the computer not yet shown in the add screen. */
    val incoming = MutableStateFlow<AddRequest?>(null)

    /** Whether the add screen is visible right now (the app is in front). */
    @Volatile
    var uiVisible = false

    fun deliverIncoming(request: AddRequest) {
        val merged = incoming.updateAndGet { old ->
            if (old == null) request else request.copy(text = old.text + "\n" + request.text, fileName = null)
        }!!
        if (!uiVisible) notifier.linksReceived(merged.text.lines().size)
    }


    val platform by lazy { AndroidPlatform(this) }
    val python by lazy { PythonFiles(this) }
    val prefs by lazy { Prefs(SharedPrefsStore(getSharedPreferences("settings", MODE_PRIVATE)), controller) }
    val storage by lazy { StorageManager(this) }
    val network by lazy { AndroidNetworkMonitor(this) }
    val scheduler by lazy { AlarmScheduler(this) }
    val notifier by lazy { Notifier(this, storage, prefs) }
    val logger by lazy { Logger(platform, controller) }
    val controller: DownloadController by lazy {
        // Where yt-dlp was kept before 0.8.0, and what page reads ended by the system left behind.
        for (old in listOf("helpers", "ytdlp")) File(cacheDir, old).deleteRecursively()
        DownloadController.start(
            CoreConfig(
                dataDir = filesDir.path,
                cacheDir = cacheDir.path,
                downloadDir = storage.defaultDir(false).path,
                hiddenDownloadDir = storage.defaultDir(true).path,
                vaultDir = storage.vaultDir().path,
                ffmpeg = platform.ffmpeg?.path,
                helpersDir = File(noBackupFilesDir, "helpers").path,
                hasPython = python.available,
                legacyStats = getDatabasePath("stats.db").takeIf { it.isFile }?.path,
                language = resources.configuration.locales[0].language,
            ),
            AndroidHost(this, { notifier }, scheduler, python),
        ).also { c ->
            MainScope().launch { network.state.collect { c.setNetwork(it.connected, it.unmetered, it.type) } }
        }
    }
}

val Context.app: SaganakApp get() = applicationContext as SaganakApp
