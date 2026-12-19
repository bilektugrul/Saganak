package dev.saganak.service

import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.saganak.BuildConfig
import dev.saganak.app
import dev.saganak.core.LinkReceiver

/**
 * Receives links the extension on the computer sends over the local network. Runs as a `connectedDevice` foreground
 * service so the process stays alive while the setting is on.
 */
class LinkReceiverService : Service() {

    private val receiver by lazy {
        LinkReceiver(
            code = { app.prefs.linkCode() },
            deviceName = "${Build.MANUFACTURER} ${Build.MODEL}",
            version = BuildConfig.VERSION_NAME,
            page = { app.controller.remotePage() },
            onRemote = { app.controller.remoteAnswer(it) },
            onSeen = { app.prefs.noteExtensionSeen() },
        ) { app.deliverIncoming(it) }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        if (!goForeground()) return
        port = runCatching { receiver.start() }.getOrDefault(0)
    }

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
        receiver.stop()
        port = 0
        super.onDestroy()
    }

    companion object {
        /** The port being listened on; 0 if the service isn't running. */
        @Volatile
        var port = 0
            private set

        /** Starts or stops the service per the setting. If it can't start in the background, it's retried on the next launch. */
        fun sync(context: Context) {
            val intent = Intent(context, LinkReceiverService::class.java)
            if (context.app.prefs.current.receiveLinks) {
                runCatching { ContextCompat.startForegroundService(context, intent) }
            } else {
                context.stopService(intent)
            }
        }
    }
}
