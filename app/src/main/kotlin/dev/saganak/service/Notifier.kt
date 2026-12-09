package dev.saganak.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import dev.saganak.MainActivity
import dev.saganak.R
import dev.saganak.core.LiveStats
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.data.Prefs
import dev.saganak.engine.Format
import dev.saganak.engine.ResumeSupport
import dev.saganak.storage.StorageManager

class Notifier(
    private val context: Context,
    private val storage: StorageManager,
    private val prefs: Prefs,
) {
    private val nm = context.getSystemService(NotificationManager::class.java)
    private val posted = HashSet<Long>()

    init {
        nm.createNotificationChannels(
            listOf(
                NotificationChannel(CH_ACTIVE, context.getString(R.string.channel_active), NotificationManager.IMPORTANCE_LOW)
                    .apply { setShowBadge(false) },
                NotificationChannel(CH_DONE, context.getString(R.string.channel_done), NotificationManager.IMPORTANCE_DEFAULT),
                NotificationChannel(CH_ALERT, context.getString(R.string.channel_alert), NotificationManager.IMPORTANCE_DEFAULT),
            )
        )
    }

    private fun canPost(): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED ||
            android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU

    private fun openApp(id: Long = -1): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_OPEN_ID, id)
        return PendingIntent.getActivity(context, id.toInt(), intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun action(action: String, id: Long): PendingIntent {
        val intent = Intent(context, NotificationActionReceiver::class.java)
            .setAction(action)
            .putExtra(NotificationActionReceiver.EXTRA_ID, id)
        val code = (action.hashCode() * 31 + id.toInt())
        return PendingIntent.getBroadcast(context, code, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun speedText(speed: Long) = Format.speed(speed, prefs.current.speedInBits)

    /** Ön plan servisinin özet bildirimi. */
    fun foreground(items: List<DownloadItem>, live: Map<Long, LiveStats>): Notification {
        val running = items.filter { it.status.isRunning }
        val speed = running.sumOf { live[it.id]?.speed ?: 0L }
        val title = if (running.isEmpty()) context.getString(R.string.notif_preparing)
        else context.resources.getQuantityString(R.plurals.notif_downloading_count, running.size, running.size)
        val totalBytes = running.sumOf { (live[it.id]?.total ?: it.totalBytes).coerceAtLeast(0) }
        val doneBytes = running.sumOf { live[it.id]?.downloaded ?: it.downloadedBytes }
        val waiting = running.count { it.status == DownloadStatus.WAITING_NETWORK }
        val text = buildString {
            append(speedText(speed))
            if (totalBytes > 0) append(" · ").append(Format.bytes(doneBytes)).append(" / ").append(Format.bytes(totalBytes))
            if (waiting > 0) append(" · ").append(context.getString(R.string.status_waiting_network))
        }
        return NotificationCompat.Builder(context, CH_ACTIVE)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(title)
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setGroup(GROUP_ACTIVE)
            .setGroupSummary(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .setProgress(100, if (totalBytes > 0) (doneBytes * 100 / totalBytes).toInt() else 0, totalBytes <= 0 && running.isNotEmpty())
            .setContentIntent(openApp())
            .addAction(0, context.getString(R.string.action_pause_all), action(NotificationActionReceiver.ACTION_PAUSE_ALL, -1))
            .build()
    }

    /** İndirme başına ilerleme bildirimleri. */
    fun updateProgress(items: List<DownloadItem>, live: Map<Long, LiveStats>) {
        if (!canPost()) return
        val show = if (prefs.current.notifyPerDownload) items.filter { it.status.isRunning } else emptyList()
        val ids = show.map { it.id }.toSet()
        synchronized(posted) {
            (posted - ids).forEach { nm.cancel(notifId(it)) }
            posted.retainAll(ids)
            posted.addAll(ids)
        }
        for (item in show) {
            val stats = live[item.id]
            val total = stats?.total ?: item.totalBytes
            val done = stats?.downloaded ?: item.downloadedBytes
            val text = when (item.status) {
                DownloadStatus.WAITING_NETWORK -> context.getString(R.string.status_waiting_network)
                DownloadStatus.CONNECTING -> context.getString(R.string.status_connecting)
                DownloadStatus.VERIFYING -> context.getString(R.string.status_verifying)
                else -> buildString {
                    append(Format.bytes(done))
                    if (total > 0) append(" / ").append(Format.bytes(total))
                    stats?.let { append(" · ").append(speedText(it.speed)) }
                    if (stats != null && stats.eta >= 0) append(" · ").append(Format.duration(stats.eta))
                }
            }
            val b = NotificationCompat.Builder(context, CH_ACTIVE)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle(item.fileName)
                .setContentText(text)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSilent(true)
                .setGroup(GROUP_ACTIVE)
                .setProgress(100, if (total > 0) (done * 100 / total).toInt() else 0, total <= 0)
                .setContentIntent(openApp(item.id))
            // Devam edemeyen indirme bildirimden sorusuz duraklatılmasın; onay uygulama içinde istenir.
            if (item.resumeSupport != ResumeSupport.NOT_SUPPORTED) {
                b.addAction(0, context.getString(R.string.action_pause), action(NotificationActionReceiver.ACTION_PAUSE, item.id))
            }
            b.addAction(0, context.getString(R.string.action_cancel), action(NotificationActionReceiver.ACTION_CANCEL, item.id))
            nm.notify(notifId(item.id), b.build())
        }
    }

    fun clearProgress() {
        synchronized(posted) {
            posted.forEach { nm.cancel(notifId(it)) }
            posted.clear()
        }
    }

    fun completed(item: DownloadItem) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val uri = storage.contentUri(item)
        val b = NotificationCompat.Builder(context, CH_DONE)
            .setSmallIcon(R.drawable.ic_stat_done)
            .setContentTitle(item.fileName)
            .setContentText(
                if (item.errorKind == ErrorKind.CHECKSUM_MISMATCH) context.getString(R.string.notif_checksum_mismatch)
                else context.getString(R.string.notif_completed, Format.bytes(item.totalBytes))
            )
            .setAutoCancel(true)
            .setContentIntent(openApp(item.id))
        if (uri != null) {
            val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, item.mimeType ?: context.contentResolver.getType(uri) ?: "*/*")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            val open = PendingIntent.getActivity(
                context, item.id.toInt(), Intent.createChooser(view, null).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            b.setContentIntent(open)
            b.addAction(0, context.getString(R.string.action_open), open)
        }
        nm.notify(notifId(item.id), b.build())
    }

    fun failed(item: DownloadItem) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(R.drawable.ic_stat_error)
            .setContentTitle(item.fileName)
            .setContentText(context.getString(errorText(item.errorKind)))
            .setAutoCancel(true)
            .setContentIntent(openApp(item.id))
            .addAction(0, context.getString(R.string.action_retry), action(NotificationActionReceiver.ACTION_RESUME, item.id))
            .build()
        nm.notify(notifId(item.id), n)
    }

    /** Sistem arka plan indirmesini durdurdu; kullanıcı dokununca devam edilir. */
    fun resumeNeeded(timeout: Boolean) {
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(context.getString(R.string.notif_paused_by_system))
            .setContentText(context.getString(if (timeout) R.string.notif_timeout_text else R.string.notif_background_text))
            .setAutoCancel(true)
            .setContentIntent(openApp())
            .addAction(0, context.getString(R.string.action_resume_all), action(NotificationActionReceiver.ACTION_RESUME_ALL, -1))
            .build()
        nm.notify(ID_NOTICE, n)
    }

    fun cancel(id: Long) {
        synchronized(posted) { posted.remove(id) }
        nm.cancel(notifId(id))
    }

    private fun notifId(id: Long) = 1000 + id.toInt()

    companion object {
        const val CH_ACTIVE = "active"
        const val CH_DONE = "done"
        const val CH_ALERT = "alert"
        const val GROUP_ACTIVE = "dev.saganak.ACTIVE"
        const val ID_FOREGROUND = 1
        const val ID_NOTICE = 2

        fun errorText(kind: ErrorKind?): Int = when (kind) {
            ErrorKind.NETWORK -> R.string.error_network
            ErrorKind.LINK_EXPIRED -> R.string.error_link_expired
            ErrorKind.HTTP -> R.string.error_http
            ErrorKind.CHALLENGE -> R.string.error_challenge
            ErrorKind.FILE_CHANGED -> R.string.error_file_changed
            ErrorKind.RESUME_UNSUPPORTED -> R.string.error_resume_unsupported
            ErrorKind.STORAGE -> R.string.error_storage
            ErrorKind.CHECKSUM_MISMATCH -> R.string.error_checksum
            ErrorKind.SYSTEM_TIMEOUT -> R.string.error_system_timeout
            ErrorKind.BACKGROUND_RESTRICTED -> R.string.error_background
            ErrorKind.UNKNOWN, null -> R.string.error_unknown
        }
    }
}
