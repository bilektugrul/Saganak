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
 * Bilgisayardaki eklentinin yerel ağdan gönderdiği bağlantıları alır. Ayar açık olduğu sürece süreç canlı kalsın diye
 * `connectedDevice` türünde ön plan servisi olarak çalışır.
 */
class LinkReceiverService : Service() {

    private val receiver by lazy {
        LinkReceiver({ app.prefs.linkCode() }, "${Build.MANUFACTURER} ${Build.MODEL}", BuildConfig.VERSION_NAME) { app.deliverIncoming(it) }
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
        /** Dinlenen kapı; servis çalışmıyorsa 0. */
        @Volatile
        var port = 0
            private set

        /** Ayara göre servisi başlatır ya da durdurur. Arka planda başlatılamazsa bir sonraki açılışta yeniden denenir. */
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
