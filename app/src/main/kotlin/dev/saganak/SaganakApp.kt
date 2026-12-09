package dev.saganak

import dev.saganak.resources.*
import dev.saganak.resources.Res
import android.app.Application
import android.content.Context
import android.os.Build
import androidx.sqlite.driver.AndroidSQLiteDriver
import dev.saganak.core.Logger
import dev.saganak.data.LogCategory
import dev.saganak.data.LogDb
import dev.saganak.data.LogLevel
import dev.saganak.core.DownloadController
import dev.saganak.core.AlarmScheduler
import dev.saganak.core.AndroidNetworkMonitor
import dev.saganak.core.AndroidPlatform
import dev.saganak.core.StatsRecorder
import dev.saganak.data.DownloadDb
import dev.saganak.data.DownloadRepository
import dev.saganak.data.Prefs
import dev.saganak.data.SharedPrefsStore
import dev.saganak.data.StatsDb
import dev.saganak.service.Notifier
import dev.saganak.storage.StorageManager

class SaganakApp : Application() {

    override fun onCreate() {
        super.onCreate()
        logger.log(
            LogLevel.INFO, LogCategory.SYSTEM, Res.string.log_app_started,
            BuildConfig.VERSION_NAME, Build.VERSION.RELEASE, "${Build.MANUFACTURER} ${Build.MODEL}",
        )
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= TRIM_MEMORY_UI_HIDDEN) controller.trimMemory()
    }

    val platform by lazy { AndroidPlatform(this) }
    val prefs by lazy { Prefs(SharedPrefsStore(getSharedPreferences("settings", MODE_PRIVATE))) }
    val repository by lazy { DownloadRepository(DownloadDb(AndroidSQLiteDriver(), getDatabasePath("downloads.db").path)) }
    val storage by lazy { StorageManager(this) }
    val network by lazy { AndroidNetworkMonitor(this) }
    val scheduler by lazy { AlarmScheduler(this) }
    val notifier by lazy { Notifier(this, storage, prefs) }
    val stats by lazy { StatsRecorder(StatsDb(AndroidSQLiteDriver(), getDatabasePath("stats.db").path)) }
    val logger by lazy { Logger(platform, LogDb(AndroidSQLiteDriver(), getDatabasePath("logs.db").path), prefs) }
    val controller by lazy { DownloadController(platform, repository, prefs, storage, network, scheduler, notifier, stats, logger) }
}

val Context.app: SaganakApp get() = applicationContext as SaganakApp
