package dev.saganak.core

import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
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

/** What became of something sent; [now] is how its files go. */
fun FfiSent.stateText(now: FfiSending?): StringResource = when (state) {
    "QUEUED" -> if (late) Res.string.sent_late else Res.string.sent_sending
    "DELIVERED" -> Res.string.sent_delivered
    "ACCEPTED" -> offer?.let { offer ->
        when {
            offer.failed -> Res.string.sent_not_saved
            offer.paused -> Res.string.sent_paused
            now?.connected == true -> Res.string.sent_sending
            offer.held -> Res.string.sent_not_here
            maxOf(offer.done, now?.done ?: 0uL) == 0uL -> Res.string.sent_sending
            else -> Res.string.sent_away
        }
    } ?: Res.string.request_state_accepted
    "REJECTED" -> Res.string.request_state_rejected
    "EXPIRED" -> Res.string.sent_expired
    "DONE" -> Res.string.sent_done
    "STOPPED" -> Res.string.sent_stopped
    else -> when (error) {
        "unpaired" -> Res.string.sent_unpaired
        "timeout" -> Res.string.sent_timeout
        "version" -> Res.string.sent_version
        "old" -> Res.string.sent_old
        "changed" -> Res.string.sent_changed
        "gone", "reselect" -> Res.string.sent_gone
        "cancelled" -> Res.string.sent_cancelled
        else -> Res.string.sent_failed
    }
}
