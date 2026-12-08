package dev.saganak.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.net.wifi.WifiManager
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.saganak.app
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** İndirmeler sürerken süreci canlı tutan `dataSync` türünde ön plan servisi. */
class DownloadService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        isRunning = true
        if (!goForeground()) return
        acquireLocks()
        val controller = app.controller
        val notifier = app.notifier
        scope.launch {
            while (isActive) {
                val items = app.repository.items.value
                val live = controller.live.value
                notifier.updateProgress(items, live)
                runCatching { getSystemService(android.app.NotificationManager::class.java).notify(Notifier.ID_FOREGROUND, notifier.foreground(items, live)) }
                delay(1_000)
            }
        }
        scope.launch {
            @OptIn(FlowPreview::class)
            controller.activeIds.debounce(1_500).first { it.isEmpty() }
            notifier.clearProgress()
            ServiceCompat.stopForeground(this@DownloadService, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!goForeground()) return START_NOT_STICKY
        return START_NOT_STICKY
    }

    /** Android 15+ bazı durumlarda (ör. açılış yayını) `dataSync` başlatmayı reddeder. */
    private fun goForeground(): Boolean {
        val notification = app.notifier.foreground(app.repository.items.value, app.controller.live.value)
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC else 0
        return try {
            ServiceCompat.startForeground(this, Notifier.ID_FOREGROUND, notification, type)
            true
        } catch (e: Exception) {
            app.controller.onForegroundDenied()
            stopSelf()
            false
        }
    }

    /** Android 15+: `dataSync` için günlük süre doldu. Birkaç saniye içinde durmazsak süreç çöker. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        app.controller.onSystemTimeout()
        app.notifier.clearProgress()
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    /** Ekran kapalıyken CPU ve Wi-Fi uykuya geçip indirmeyi yavaşlatmasın. */
    @Suppress("DEPRECATION")
    private fun acquireLocks() {
        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Saganak:download")
            .apply { setReferenceCounted(false); acquire(12 * 60 * 60 * 1000L) }
        val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) WifiManager.WIFI_MODE_FULL_LOW_LATENCY
        else WifiManager.WIFI_MODE_FULL_HIGH_PERF
        wifiLock = applicationContext.getSystemService(WifiManager::class.java)
            ?.createWifiLock(mode, "Saganak:download")
            ?.apply { setReferenceCounted(false); acquire() }
    }

    override fun onDestroy() {
        runCatching { wakeLock?.takeIf { it.isHeld }?.release() }
        runCatching { wifiLock?.takeIf { it.isHeld }?.release() }
        isRunning = false
        scope.cancel()
        super.onDestroy()
    }

    companion object {
        @Volatile
        var isRunning = false
            private set

        /** Servisi başlatır; sistem arka plandan başlatmaya izin vermezse false döner. */
        fun start(context: Context): Boolean = try {
            ContextCompat.startForegroundService(context, Intent(context, DownloadService::class.java))
            true
        } catch (e: IllegalStateException) {
            false
        } catch (e: SecurityException) {
            false
        }
    }
}
