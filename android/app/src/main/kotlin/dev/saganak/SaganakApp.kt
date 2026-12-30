package dev.saganak

import dev.saganak.resources.*
import dev.saganak.resources.Res
import android.app.Application
import android.content.ComponentName
import android.content.Context
import android.content.pm.PackageManager
import android.content.res.Configuration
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
import dev.saganak.core.notSent
import dev.saganak.core.offerOpen
import dev.saganak.core.ffi.CoreConfig
import dev.saganak.core.ffi.FfiPairView
import dev.saganak.core.ffi.setLanguage
import dev.saganak.data.Prefs
import dev.saganak.data.SharedPrefsStore
import dev.saganak.service.LinkReceiverService
import dev.saganak.service.Notifier
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import dev.saganak.storage.SharedFiles
import dev.saganak.storage.StorageManager
import dev.saganak.ui.waiting
import java.io.File

open class SaganakApp : Application() {
    private var writtenIn = ""

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(AppLanguage.wrap(base))
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        AppLanguage.wrap(this)
        followLanguage()
    }

    /** Has the core and the notifications follow the app's language. */
    fun followLanguage() {
        val tag = AppLanguage.current()
        if (tag == writtenIn) return
        writtenIn = tag
        setLanguage(tag)
        notifier.languageChanged()
    }

    override fun onCreate() {
        super.onCreate()
        logger.log(
            LogLevel.INFO, LogCategory.SYSTEM, Res.string.log_app_started,
            BuildConfig.VERSION_NAME, Build.VERSION.RELEASE, "${Build.MANUFACTURER} ${Build.MODEL}",
        )
        prefs.handOverLinkCode(controller::adoptReceiverCode)
        MainScope().launch {
            combine(prefs.settings.map { it.receiveLinks }, controller.offersOpen) { links, files -> links to files }.distinctUntilChanged()
                .collect { LinkReceiverService.sync(this@SaganakApp) }
        }
        MainScope().launch { controller.devices.map { it.isNotEmpty() }.distinctUntilChanged().collect { offerSharing(it) } }
        MainScope().launch {
            var before = controller.sent.value.associateBy { it.id }
            controller.sent.collect { all ->
                all.filter { s -> before[s.id]?.let { it.offerOpen && !it.notSent } == true && (s.state == "DONE" || s.notSent) }.forEach(notifier::filesSent)
                before = all.associateBy { it.id }
                notifier.refreshLinkReceiver()
            }
        }
        // Pairing turns receiving on in the core.
        MainScope().launch { controller.pairing.collect { if (it is FfiPairView.Done) prefs.reload() } }
        MainScope().launch {
            controller.requests.collect { all ->
                notifier.refreshRequests(all.filter { it.waiting })
                notifier.refreshLinkReceiver()
            }
        }
    }

    /** Shows "Send to device" in other apps' share menus while there is a paired device. */
    private fun offerSharing(on: Boolean) {
        val target = ComponentName(this, MainActivity.SHARE_TO_DEVICE)
        val wanted = if (on) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DISABLED
        val now = packageManager.getComponentEnabledSetting(target)
        if (now == wanted || !on && now == PackageManager.COMPONENT_ENABLED_STATE_DEFAULT) return
        packageManager.setComponentEnabledSetting(target, wanted, PackageManager.DONT_KILL_APP)
    }

    /** Whether the app is in front. */
    @Volatile
    var uiVisible = false

    val platform by lazy { AndroidPlatform(this) }
    val python by lazy { PythonFiles(this) }
    val prefs by lazy { Prefs(SharedPrefsStore(getSharedPreferences("settings", MODE_PRIVATE)), controller) }
    val storage by lazy { StorageManager(this) }
    val sharedFiles by lazy { SharedFiles(this, controller) }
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
                language = AppLanguage.current().also { writtenIn = it },
                devicesFile = File(noBackupFilesDir, "devices.json").path,
                deviceName = "${Build.MANUFACTURER} ${Build.MODEL}",
            ),
            AndroidHost(this, { notifier }, scheduler, python),
        ).also { c ->
            MainScope().launch { network.state.collect { c.setNetwork(it.connected, it.unmetered, it.type) } }
        }
    }
}

val Context.app: SaganakApp get() = applicationContext as SaganakApp
