package dev.saganak.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.saganak.BuildConfig
import dev.saganak.app
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Keeps the core's receiver for the browser extension and other devices running. Runs as a `connectedDevice` foreground
 * service so the process stays alive while the setting is on or a device fetches files from here.
 */
class LinkReceiverService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val locks by lazy { TransferLocks(this, "Saganak:send") }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        if (!goForeground()) return
        startReceiver()
        scope.launch {
            val power = getSystemService(PowerManager::class.java)
            app.controller.sending.collect {
                if (it.isEmpty()) locks.release() else locks.hold(HOLD_MS)
                if (it.isEmpty() || power.isInteractive) app.notifier.refreshLinkReceiver()
            }
        }
    }

    private fun startReceiver() = app.controller.startReceiver("${Build.MANUFACTURER} ${Build.MODEL}", BuildConfig.VERSION_NAME)

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (!goForeground()) return START_NOT_STICKY
        return START_STICKY
    }

    private fun goForeground(): Boolean {
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE else 0
        return try {
            ServiceCompat.startForeground(this, Notifier.ID_LINK_RECEIVER, app.notifier.linkReceiver(), type)
            true
        } catch (e: Exception) {
            stopSelf()
            false
        }
    }

    override fun onDestroy() {
        scope.cancel()
        locks.release()
        // Stops it too, unless a device is being paired.
        startReceiver()
        super.onDestroy()
    }

    companion object {
        /** What is being sent comes every second; a lock nobody renews lets go by itself. */
        private const val HOLD_MS = 10 * 60 * 1000L

        /** Starts or stops the service per the setting and the files being sent. If it can't start in the background, it's retried on the next launch. */
        fun sync(context: Context) {
            val intent = Intent(context, LinkReceiverService::class.java)
            if (context.app.prefs.current.receiveLinks || context.app.controller.offersOpen.value) {
                runCatching { ContextCompat.startForegroundService(context, intent) }
            } else {
                context.stopService(intent)
            }
        }
    }
}
