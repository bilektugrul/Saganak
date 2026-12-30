package dev.saganak.core

import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource

/** Files offered to a device that may still fetch them. */
val FfiSent.offerOpen: Boolean get() = offer != null && (state == "QUEUED" || state == "DELIVERED" || state == "ACCEPTED")

/** Its device can't connect to this one to fetch the files. */
val FfiSent.notReached: Boolean get() = offerOpen && state != "QUEUED" && error == "blocked"

/** They couldn't be sent, or couldn't be saved there. */
val FfiSent.notSent: Boolean get() = state == "FAILED" || state == "ACCEPTED" && offer?.failed == true

val FfiSent.late: Boolean get() = state == "QUEUED" && tries > 0u

/** What became of a link sent to a device. */
fun FfiSent.stateText(): StringResource = when (state) {
    "QUEUED" -> if (late) Res.string.sent_late else Res.string.sent_sending
    "DELIVERED" -> Res.string.sent_delivered
    "ACCEPTED" -> Res.string.request_state_accepted
    "REJECTED" -> Res.string.request_state_rejected
    "EXPIRED" -> Res.string.sent_expired
    else -> when (error) {
        "unpaired" -> Res.string.sent_unpaired
        "timeout" -> Res.string.sent_timeout
        "version" -> Res.string.sent_version
        else -> Res.string.sent_failed
    }
}

/** How files sent to a device stand, and what that is among the downloads. */
enum class SendState(val text: StringResource, val status: DownloadStatus) {
    ASKING(Res.string.send_state_asking, DownloadStatus.QUEUED),
    WAITS_FOR_DEVICE(Res.string.status_waiting_device, DownloadStatus.QUEUED),
    WAITS_FOR_ANSWER(Res.string.send_state_asking, DownloadStatus.QUEUED),
    STARTING(Res.string.sent_sending, DownloadStatus.QUEUED),
    RUNNING(Res.string.sent_sending, DownloadStatus.DOWNLOADING),
    AWAY(Res.string.status_waiting_device, DownloadStatus.WAITING_NETWORK),
    HELD(Res.string.status_waiting_network, DownloadStatus.WAITING_NETWORK),
    PAUSED(Res.string.status_paused, DownloadStatus.PAUSED),
    PAUSED_THERE(Res.string.send_state_paused_there, DownloadStatus.PAUSED),
    NOT_SAVED(Res.string.send_state_failed, DownloadStatus.FAILED),
    FAILED(Res.string.send_state_failed, DownloadStatus.FAILED),
    REJECTED(Res.string.request_state_rejected, DownloadStatus.FAILED),
    EXPIRED(Res.string.send_state_expired, DownloadStatus.FAILED),
    STOPPED(Res.string.send_state_stopped, DownloadStatus.FAILED),
    DONE(Res.string.send_state_done, DownloadStatus.COMPLETED);

    val canPause: Boolean get() = this == STARTING || this == RUNNING || this == AWAY || this == HELD
    /** Files are left that didn't arrive and are no longer on their way. */
    val canRepeat: Boolean get() = this == NOT_SAVED || this == FAILED || this == REJECTED || this == EXPIRED || this == STOPPED
    val canStop: Boolean get() = this == NOT_SAVED || !canRepeat && this != DONE
    /** Accepted there and not over. */
    val hasProgress: Boolean get() = canPause || this == PAUSED || this == PAUSED_THERE || this == NOT_SAVED
}

/** [now] is how the files go. */
fun FfiSent.sendState(now: FfiSending?): SendState = when (state) {
    "QUEUED" -> if (late) SendState.WAITS_FOR_DEVICE else SendState.ASKING
    "DELIVERED" -> SendState.WAITS_FOR_ANSWER
    "ACCEPTED" -> when {
        offer?.failed == true -> SendState.NOT_SAVED
        offer?.onHold == true -> SendState.PAUSED
        offer?.paused == true -> SendState.PAUSED_THERE
        now?.connected == true -> SendState.RUNNING
        offer?.held == true -> SendState.HELD
        doneOf(now) == 0L -> SendState.STARTING
        else -> SendState.AWAY
    }
    "REJECTED" -> SendState.REJECTED
    "EXPIRED" -> SendState.EXPIRED
    "DONE" -> SendState.DONE
    "STOPPED" -> SendState.STOPPED
    else -> SendState.FAILED
}

/** What a state means where it doesn't tell by itself. */
fun FfiSent.sendReason(state: SendState): StringResource? = when (state) {
    SendState.WAITS_FOR_DEVICE -> Res.string.send_why_later
    SendState.AWAY -> Res.string.send_why_away
    SendState.HELD -> Res.string.send_why_held
    SendState.NOT_SAVED -> Res.string.send_why_not_saved
    SendState.FAILED -> when (error) {
        "unpaired" -> Res.string.send_why_unpaired
        "timeout" -> Res.string.send_why_timeout
        "version" -> Res.string.send_why_version
        "old" -> Res.string.send_why_old
        "changed" -> Res.string.send_why_changed
        "gone", "reselect" -> Res.string.send_why_gone
        "cancelled" -> Res.string.send_why_cancelled
        else -> Res.string.send_why_failed
    }
    else -> null
}

fun FfiSent.doneOf(now: FfiSending?): Long {
    val offer = offer ?: return 0
    return maxOf(offer.done, now?.done ?: 0uL).coerceAtMost(offer.size).toLong()
}

/** The number of something sent in the download list, below those of all downloads. */
fun entryIdOf(sent: Long): Long = -1 - sent

/** Which of the things sent a number in the list stands for; null for a download. */
fun sentIdOf(entry: Long): Long? = if (entry < -1) -1 - entry else null

/** Files sent to a device in the form of a download, for the order, the filters and the selection. */
fun FfiSent.entry(now: FfiSending?): DownloadItem {
    val state = sendState(now)
    return DownloadItem(
        id = entryIdOf(id),
        url = "device://$deviceId",
        fileName = title,
        totalBytes = offer?.size?.toLong() ?: 0,
        downloadedBytes = doneOf(now),
        status = state.status,
        errorKind = if (state == SendState.STOPPED) ErrorKind.OFFER_ENDED else null,
        createdAt = createdAt,
    )
}
