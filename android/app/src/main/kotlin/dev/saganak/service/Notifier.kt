package dev.saganak.service

import dev.saganak.core.plural
import dev.saganak.core.str
import dev.saganak.resources.*
import dev.saganak.resources.Res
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
import dev.saganak.app
import dev.saganak.core.DownloadNotifier
import dev.saganak.core.LiveStats
import dev.saganak.core.errorText
import dev.saganak.core.entryIdOf
import dev.saganak.core.notSent
import dev.saganak.core.sendReason
import dev.saganak.core.sendState
import dev.saganak.core.offerOpen
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiTorrentProblem
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.data.Prefs
import dev.saganak.engine.Format
import dev.saganak.engine.ResumeSupport
import dev.saganak.storage.StorageManager
import dev.saganak.ui.heldColumns
import dev.saganak.ui.networkName
import dev.saganak.ui.waiting
import org.jetbrains.compose.resources.StringResource

class Notifier(
    private val context: Context,
    private val storage: StorageManager,
    private val prefs: Prefs,
) : DownloadNotifier {
    private val nm = context.getSystemService(NotificationManager::class.java)
    private val posted = HashSet<Long>()

    init {
        nameChannels()
    }

    private fun nameChannels() {
        nm.createNotificationChannels(
            listOf(
                NotificationChannel(CH_ACTIVE, str(Res.string.channel_active), NotificationManager.IMPORTANCE_LOW)
                    .apply { setShowBadge(false) },
                NotificationChannel(CH_DONE, str(Res.string.channel_done), NotificationManager.IMPORTANCE_DEFAULT),
                NotificationChannel(CH_ALERT, str(Res.string.channel_alert), NotificationManager.IMPORTANCE_DEFAULT),
                NotificationChannel(CH_REQUESTS, str(Res.string.channel_links), NotificationManager.IMPORTANCE_HIGH),
            )
        )
    }

    fun languageChanged() {
        nameChannels()
        refreshLinkReceiver()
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

    /** The persistent notification of what other devices reach: files being sent, or the link receiver. */
    fun linkReceiver(): Notification {
        val controller = context.app.controller
        val open = controller.sent.value.filter { it.offerOpen }
        val sending = controller.sending.value
        val going = open.filter { it.id in sending }
        if (going.isNotEmpty()) return filesOnTheirWay(going, sending)
        if (open.isNotEmpty() && !prefs.current.receiveLinks) return filesOnTheirWay(open, emptyMap())
        val waiting = context.app.controller.requests.value.count { it.waiting }
        return NotificationCompat.Builder(context, CH_ACTIVE)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(str(Res.string.link_receiver_running))
            .setContentText(
                if (waiting > 0) plural(Res.plurals.requests_banner, waiting, waiting) else str(Res.string.link_receiver_from),
            )
            .setContentIntent(openRemote())
            .addAction(0, str(Res.string.link_receiver_requests), openRequests(0))
            .addAction(0, str(Res.string.link_receiver_stop), action(NotificationActionReceiver.ACTION_STOP_RECEIVING, 0))
            .setOngoing(true)
            .setSilent(true)
            .build()
    }

    private fun filesOnTheirWay(offers: List<FfiSent>, sending: Map<Long, FfiSending>): Notification {
        val files = offers.sumOf { it.offer?.files?.toInt() ?: 0 }
        val names = offers.map { it.device }.distinct().joinToString(", ")
        val done = sending.values.sumOf { it.done.toLong() }
        val total = sending.values.sumOf { it.total.toLong() }
        val speed = sending.values.sumOf { it.speed.toLong() }
        val text = if (sending.values.none { it.connected }) str(Res.string.status_waiting_device)
        else "${Format.bytes(done)} / ${Format.bytes(total)} · ${speedText(speed)}"
        return NotificationCompat.Builder(context, CH_ACTIVE)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(plural(Res.plurals.notif_sending, files, files, names))
            .setContentText(text)
            .setProgress(if (total > 0) 100 else 0, if (total > 0) (done * 100 / total).toInt() else 0, false)
            .setContentIntent(offers.singleOrNull()?.let { openApp(entryIdOf(it.id)) } ?: openSent())
            .addAction(0, str(Res.string.sent_stop), action(NotificationActionReceiver.ACTION_STOP_SENDING, 0))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .build()
    }

    /** Files a device has now, or that couldn't be sent. */
    fun filesSent(sent: FfiSent) {
        val offer = sent.offer
        if (offer == null || context.app.uiVisible || !canPost()) return
        val files = offer.files.toInt()
        val b = NotificationCompat.Builder(context, if (sent.notSent) CH_ALERT else CH_DONE).setAutoCancel(true).setContentIntent(openApp(entryIdOf(sent.id)))
        if (sent.notSent) {
            b.setSmallIcon(R.drawable.ic_stat_error).setContentTitle(str(Res.string.notif_not_sent, sent.title)).setContentText(sent.sendReason(sent.sendState(null))?.let { str(it) })
        } else {
            b.setSmallIcon(R.drawable.ic_stat_done).setContentTitle(plural(Res.plurals.notif_sent, files, files))
                .setContentText("${sent.device} · ${Format.bytes(offer.size.toLong())}")
        }
        nm.notify(TAG_SENT, sent.id.toInt(), b.build())
    }

    /** Shows how many requests wait now, while requests are received. */
    fun refreshLinkReceiver() {
        if (nm.activeNotifications.any { it.id == ID_LINK_RECEIVER }) nm.notify(ID_LINK_RECEIVER, linkReceiver())
    }

    override fun requestWaiting(request: FfiRequest, waiting: Int) {
        if (!context.app.uiVisible) showRequests(request, waiting, alert = true)
    }

    /** Brings the shown request notification up to date without a sound; one that was swiped away stays away. */
    fun refreshRequests(waiting: List<FfiRequest>) {
        if (waiting.isEmpty()) clearRequests()
        else if (nm.activeNotifications.any { it.id == ID_REQUESTS }) showRequests(waiting.first(), waiting.size, alert = false)
    }

    fun clearRequests() = nm.cancel(ID_REQUESTS)

    /** [request] can be answered from the notification while it is the only one of [waiting]. */
    private fun showRequests(request: FfiRequest, waiting: Int, alert: Boolean) {
        if (!canPost()) return
        val hidden = NotificationCompat.Builder(context, CH_REQUESTS)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(if (waiting == 1) str(Res.string.notif_request_hidden) else plural(Res.plurals.requests_banner, waiting, waiting))
            .build()
        val b = NotificationCompat.Builder(context, CH_REQUESTS)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setAutoCancel(true)
            .setOnlyAlertOnce(!alert)
            .setSilent(!alert)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .setPublicVersion(hidden)
        if (waiting == 1) {
            val open = openRequests(request.id)
            if (request.kind == "FILES") {
                val count = request.items.toInt()
                b.setContentTitle(plural(Res.plurals.request_offer, count, request.sender, count)).setContentText(offerText(request))
            } else {
                b.setContentTitle(request.title).setContentText(str(Res.string.notif_request_from, request.sender))
            }
            b.setContentIntent(open)
                .addAction(answer(Res.string.request_reject, requestAction(NotificationActionReceiver.ACTION_REJECT_REQUEST, request.id)))
                .addAction(
                    if (request.choose) answer(Res.string.request_choose, open)
                    else answer(Res.string.request_accept, requestAction(NotificationActionReceiver.ACTION_ACCEPT_REQUEST, request.id))
                )
        } else {
            b.setContentTitle(plural(Res.plurals.requests_banner, waiting, waiting)).setContentIntent(openRequests(0))
        }
        nm.notify(ID_REQUESTS, b.build())
    }

    private fun offerText(request: FfiRequest): String = buildString {
        append(request.title)
        val more = request.items.toInt() - 1
        if (more > 0) append(" ").append(plural(Res.plurals.request_more_files, more, more))
        append(" · ").append(Format.bytes(context.app.controller.offerSize(request.id)))
    }

    private fun answer(title: StringResource, intent: PendingIntent) =
        NotificationCompat.Action.Builder(0, str(title), intent).setAuthenticationRequired(true).build()

    // Pending intents that differ only in their extras are the same one, so the action carries the request's number.
    private fun requestAction(action: String, id: Long): PendingIntent {
        val intent = Intent(context, NotificationActionReceiver::class.java)
            .setAction("$action.$id")
            .putExtra(NotificationActionReceiver.EXTRA_ID, id)
        return PendingIntent.getBroadcast(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun openRemote(): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .setAction("dev.saganak.OPEN_REMOTE")
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_OPEN_REMOTE, true)
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun openSent(): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .setAction("dev.saganak.OPEN_SENT")
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_OPEN_SENT, true)
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    private fun openRequests(id: Long): PendingIntent {
        val intent = Intent(context, MainActivity::class.java)
            .setAction("dev.saganak.OPEN_REQUEST.$id")
            .setFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.EXTRA_OPEN_REQUEST, id)
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }

    /** The foreground service's summary notification. */
    fun foreground(items: List<DownloadItem>, live: Map<Long, LiveStats>, holds: Map<Long, List<String>>): Notification {
        val running = items.filter { it.status.isRunning }
        val speed = running.sumOf { live[it.id]?.speed ?: 0L }
        val sharing = items.count { it.status.isSeeding }
        val onlySharing = running.isEmpty() && sharing > 0
        val title = if (onlySharing) plural(Res.plurals.notif_sharing_count, sharing, sharing)
        else if (running.isEmpty()) str(Res.string.notif_preparing)
        else plural(Res.plurals.notif_downloading_count, running.size, running.size)
        val totalBytes = running.sumOf { (live[it.id]?.total ?: it.totalBytes).coerceAtLeast(0) }
        val doneBytes = running.sumOf { live[it.id]?.downloaded ?: it.downloadedBytes }
        val waiting = running.filter { it.status == DownloadStatus.WAITING_NETWORK }
        val ruled = waiting.any { heldColumns(holds[it.id]).isNotEmpty() }
        val text = buildString {
            if (onlySharing) return@buildString
            append(speedText(speed))
            if (sharing > 0) append(" · ").append(plural(Res.plurals.notif_sharing_count, sharing, sharing))
            if (totalBytes > 0) append(" · ").append(Format.bytes(doneBytes)).append(" / ").append(Format.bytes(totalBytes))
            if (waiting.isNotEmpty()) append(" · ").append(str(if (ruled) Res.string.notif_rule_waits else Res.string.status_waiting_network))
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
            .setProgress(if (onlySharing) 0 else 100, if (totalBytes > 0) (doneBytes * 100 / totalBytes).toInt() else 0, totalBytes <= 0 && running.isNotEmpty())
            .setContentIntent(openApp())
            .apply {
                if (sharing > 0) addAction(0, str(Res.string.torrent_stop_sharing), action(NotificationActionReceiver.ACTION_STOP_SHARING, -1))
                if (!onlySharing) addAction(0, str(Res.string.action_pause_all), action(NotificationActionReceiver.ACTION_PAUSE_ALL, -1))
            }
            .build()
    }

    /** Per-download progress notifications. */
    fun updateProgress(items: List<DownloadItem>, live: Map<Long, LiveStats>, holds: Map<Long, List<String>>) {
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
            val held = if (item.status == DownloadStatus.WAITING_NETWORK) heldColumns(holds[item.id]) else emptyList()
            val text = when (item.status) {
                DownloadStatus.WAITING_NETWORK ->
                    if (item.waitsForDevice) str(Res.string.status_waiting_device)
                    else if (held.isEmpty()) str(Res.string.status_waiting_network)
                    else str(Res.string.rule_holds, held.joinToString(", ") { str(networkName(it)) })
                DownloadStatus.CONNECTING -> str(Res.string.status_connecting)
                DownloadStatus.VERIFYING -> str(Res.string.status_verifying)
                DownloadStatus.MERGING -> str(Res.string.status_merging)
                else -> buildString {
                    item.fromDevice?.let { id ->
                        val name = context.app.controller.devices.value.firstOrNull { it.id == id }?.name
                        append(str(Res.string.notif_from_device, name ?: str(Res.string.device_unknown))).append(" · ")
                    }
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
            // A download that can't resume shouldn't be paused from the notification without asking; confirmation is asked in the app.
            if (item.resumeSupport != ResumeSupport.NOT_SUPPORTED) {
                b.addAction(0, str(Res.string.action_pause), action(NotificationActionReceiver.ACTION_PAUSE, item.id))
            }
            if (held.isNotEmpty()) b.addAction(0, str(Res.string.action_run_anyway), action(NotificationActionReceiver.ACTION_RUN_ANYWAY, item.id))
            b.addAction(0, str(Res.string.action_cancel), action(NotificationActionReceiver.ACTION_CANCEL, item.id))
            nm.notify(notifId(item.id), b.build())
        }
    }

    fun clearProgress() {
        synchronized(posted) {
            posted.forEach { nm.cancel(notifId(it)) }
            posted.clear()
        }
    }

    override fun completed(item: DownloadItem) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val uri = storage.contentUri(item)
        val b = NotificationCompat.Builder(context, CH_DONE)
            .setSmallIcon(R.drawable.ic_stat_done)
            .setContentTitle(item.fileName)
            .setContentText(
                if (item.errorKind == ErrorKind.CHECKSUM_MISMATCH) str(Res.string.notif_checksum_mismatch)
                else str(Res.string.notif_completed, Format.bytes(item.totalBytes))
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
            b.addAction(0, str(Res.string.action_open), open)
        }
        nm.notify(notifId(item.id), b.build())
    }

    override fun failed(item: DownloadItem) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(R.drawable.ic_stat_error)
            .setContentTitle(item.fileName)
            .setContentText(errorText(item))
            .setAutoCancel(true)
            .setContentIntent(openApp(item.id))
            .addAction(0, str(Res.string.action_retry), action(NotificationActionReceiver.ACTION_RESUME, item.id))
            .build()
        nm.notify(notifId(item.id), n)
    }

    override fun reviewNeeded(item: DownloadItem, missing: Int) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(R.drawable.ic_stat_error)
            .setContentTitle(item.fileName)
            .setContentText(str(Res.string.notif_review, missing))
            .setAutoCancel(true)
            .setContentIntent(openApp(item.id))
            .build()
        nm.notify(notifId(item.id), n)
    }

    override fun torrentAdded(item: DownloadItem) = torrentNote(item, Res.string.notif_torrent_added, R.drawable.ic_stat_download)

    override fun seedingDone(item: DownloadItem) = torrentNote(item, Res.string.notif_seeding_done, R.drawable.ic_stat_done)

    override fun torrentError(item: DownloadItem, problem: FfiTorrentProblem) = torrentNote(
        item,
        when (problem) {
            FfiTorrentProblem.NO_SPACE -> Res.string.notif_torrent_no_space
            FfiTorrentProblem.DISK_GONE -> Res.string.notif_torrent_disk_gone
            FfiTorrentProblem.MISSING_FILES -> Res.string.notif_torrent_missing
            FfiTorrentProblem.NOT_MOVED -> Res.string.notif_torrent_not_moved
        },
        R.drawable.ic_stat_error,
    )

    private fun torrentNote(item: DownloadItem, text: StringResource, icon: Int) {
        synchronized(posted) { posted.remove(item.id) }
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(icon)
            .setContentTitle(item.fileName)
            .setContentText(str(text))
            .setAutoCancel(true)
            .setContentIntent(openApp(item.id))
            .build()
        nm.notify(notifId(item.id), n)
    }

    /** The system stopped the background download; it resumes when the user taps. */
    override fun resumeNeeded(timeout: Boolean) {
        if (!canPost()) return
        val n = NotificationCompat.Builder(context, CH_ALERT)
            .setSmallIcon(R.drawable.ic_stat_download)
            .setContentTitle(str(Res.string.notif_paused_by_system))
            .setContentText(str(if (timeout) Res.string.notif_timeout_text else Res.string.notif_background_text))
            .setAutoCancel(true)
            .setContentIntent(openApp())
            .addAction(0, str(Res.string.action_resume_all), action(NotificationActionReceiver.ACTION_RESUME_ALL, -1))
            .build()
        nm.notify(ID_NOTICE, n)
    }

    override fun cancel(id: Long) {
        synchronized(posted) { posted.remove(id) }
        nm.cancel(notifId(id))
    }

    private fun notifId(id: Long) = 1000 + id.toInt()

    companion object {
        const val CH_ACTIVE = "active"
        const val CH_DONE = "done"
        const val CH_ALERT = "alert"
        const val CH_REQUESTS = "links"
        const val TAG_SENT = "sent"
        const val ID_LINK_RECEIVER = 4
        const val ID_REQUESTS = 3
        const val GROUP_ACTIVE = "dev.saganak.ACTIVE"
        const val ID_FOREGROUND = 1
        const val ID_NOTICE = 2
    }
}
