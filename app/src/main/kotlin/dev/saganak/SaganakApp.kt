package dev.saganak

import android.app.Application
import android.content.Context
import dev.saganak.core.DownloadController
import dev.saganak.core.NetworkMonitor
import dev.saganak.core.Scheduler
import dev.saganak.core.StatsRecorder
import dev.saganak.data.DownloadDb
import dev.saganak.data.DownloadRepository
import dev.saganak.data.Prefs
import dev.saganak.data.StatsDb
import dev.saganak.service.Notifier
import dev.saganak.storage.StorageManager

class SaganakApp : Application() {

    val prefs by lazy { Prefs(this) }
    val repository by lazy { DownloadRepository(DownloadDb(this)) }
    val storage by lazy { StorageManager(this) }
    val network by lazy { NetworkMonitor(this) }
    val scheduler by lazy { Scheduler(this) }
    val notifier by lazy { Notifier(this, storage, prefs) }
    val stats by lazy { StatsRecorder(StatsDb(this)) }
    val controller by lazy { DownloadController(this, repository, prefs, storage, network, scheduler, notifier, stats) }
}

val Context.app: SaganakApp get() = applicationContext as SaganakApp
