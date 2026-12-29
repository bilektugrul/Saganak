package dev.saganak.core

import dev.saganak.data.DownloadItem
import dev.saganak.data.ErrorKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiTorrentProblem
import org.jetbrains.compose.resources.StringResource

interface DownloadNotifier {
    fun completed(item: DownloadItem)
    fun failed(item: DownloadItem)
    /** [missing] segments of the stream couldn't be downloaded; merging waits for the user's approval. */
    fun reviewNeeded(item: DownloadItem, missing: Int)
    fun torrentAdded(item: DownloadItem)
    fun seedingDone(item: DownloadItem)
    fun torrentError(item: DownloadItem, problem: FfiTorrentProblem)
    fun resumeNeeded(timeout: Boolean)
    /** A request from another device waits for an answer, one of [waiting]. */
    fun requestWaiting(request: FfiRequest, waiting: Int)
    fun cancel(id: Long)
}

fun errorText(item: DownloadItem): String = item.offerEnded ?: str(errorText(item.errorKind))

fun errorText(kind: ErrorKind?): StringResource = when (kind) {
    ErrorKind.NETWORK -> Res.string.error_network
    ErrorKind.LINK_EXPIRED -> Res.string.error_link_expired
    ErrorKind.HTTP -> Res.string.error_http
    ErrorKind.CHALLENGE -> Res.string.error_challenge
    ErrorKind.QUOTA -> Res.string.error_quota
    ErrorKind.FILE_CHANGED -> Res.string.error_file_changed
    ErrorKind.RESUME_UNSUPPORTED -> Res.string.error_resume_unsupported
    ErrorKind.STORAGE -> Res.string.error_storage
    ErrorKind.CHECKSUM_MISMATCH -> Res.string.error_checksum
    ErrorKind.SYSTEM_TIMEOUT -> Res.string.error_system_timeout
    ErrorKind.BACKGROUND_RESTRICTED -> Res.string.error_background
    ErrorKind.MISSING_FILES -> Res.string.error_missing_files
    ErrorKind.TORRENT -> Res.string.error_torrent
    ErrorKind.OFFER_ENDED -> Res.string.error_offer_ended
    ErrorKind.UNKNOWN, null -> Res.string.error_unknown
}
