package dev.saganak.data

import dev.saganak.core.ffi.FfiTorrentSummary
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.FileCategory
import dev.saganak.engine.FileNames
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamChoice

enum class DownloadStatus {
    QUEUED, SCHEDULED, CONNECTING, DOWNLOADING, WAITING_NETWORK, VERIFYING, MERGING, PAUSED, COMPLETED, FAILED,

    /** The stream has segments that couldn't be downloaded; the user should check and approve merging. */
    REVIEW,
    METADATA, CHECKING, SEEDING, MOVING;

    val isRunning: Boolean
        get() = this == CONNECTING || this == DOWNLOADING || this == WAITING_NETWORK || this == VERIFYING ||
            this == MERGING || this == METADATA || this == CHECKING || this == MOVING
    val isPending: Boolean get() = this == QUEUED || this == SCHEDULED
    val isSeeding: Boolean get() = this == SEEDING
    val canResume: Boolean get() = this == PAUSED || this == FAILED || this == REVIEW
    val canPause: Boolean get() = isRunning || isPending || isSeeding
}

enum class ErrorKind {
    NETWORK, LINK_EXPIRED, HTTP, FILE_CHANGED, RESUME_UNSUPPORTED, STORAGE, CHECKSUM_MISMATCH,
    SYSTEM_TIMEOUT, BACKGROUND_RESTRICTED, CHALLENGE, QUOTA, MISSING_FILES, TORRENT, OFFER_ENDED, UNKNOWN,
}

enum class StorageKind { DEFAULT, PATH, SAF, VAULT }

/** A link the link collector found in a page. */
data class PageLink(val url: String, val name: String, val category: FileCategory, val text: String?)

/** A file inside a ZIP on the server. */
data class ZipItem(val name: String, val size: Long, val supported: Boolean)

data class DownloadItem(
    val id: Long = 0,
    val url: String,
    val finalUrl: String? = null,
    val fileName: String,
    val userNamed: Boolean = false,
    val mimeType: String? = null,
    val totalBytes: Long = -1,
    val downloadedBytes: Long = 0,
    val status: DownloadStatus = DownloadStatus.QUEUED,
    val resumeSupport: ResumeSupport = ResumeSupport.UNKNOWN,
    val probed: Boolean = false,
    val etag: String? = null,
    val lastModified: String? = null,
    val connections: Int = 8,
    val speedLimit: Long = 0,
    /** Don't download on metered connections; added to the rule in settings. */
    val avoidMetered: Boolean = false,
    /** Counts only with [allowedNetworks]. */
    val avoidPublic: Boolean = false,
    /** The download's own connection rule; if null, the rule in settings applies. */
    val allowedNetworks: Set<NetType>? = null,
    /** The quality, audio tracks and subtitles to embed chosen for a stream; if null, the best quality and all audio tracks. */
    val stream: StreamChoice? = null,
    val storageKind: StorageKind = StorageKind.DEFAULT,
    val dirRef: String? = null,
    val subDir: String? = null,
    val categorySubfolder: Boolean = false,
    /** Put the file in a folder named after it. */
    val ownFolder: Boolean = false,
    val partRef: String? = null,
    val fileRef: String? = null,
    val segments: String? = null,
    val options: RequestOptions = RequestOptions(),
    val checksumType: ChecksumType? = null,
    val checksumExpected: String? = null,
    val checksumActual: String? = null,
    val errorKind: ErrorKind? = null,
    val errorMessage: String? = null,
    val scheduledAt: Long = 0,
    val createdAt: Long = System.currentTimeMillis(),
    val finishedAt: Long = 0,
    /** When its record was deleted, for a download in Deleted; null for a live one. */
    val deletedAt: Long? = null,
    /** Total time spent connected; pauses not included. */
    val activeMs: Long = 0,
    /** Other addresses of the same file, used once they prove to serve the same bytes. */
    val mirrors: List<String> = emptyList(),
    /** The named queue it waits in; null for the main one. */
    val queue: String? = null,
    val output: OutputSpec = OutputSpec(),
    /** For a ZIP: the entries to fetch and unpack instead of the whole archive. */
    val zipPick: List<String> = emptyList(),
    /** For a video page read with yt-dlp: the quality to fetch when the download starts. */
    val page: PageChoice? = null,
    val torrent: FfiTorrentSummary? = null,
    /** The id of the paired device that gives the file rather than a server. */
    val fromDevice: String? = null,
    val waitsForDevice: Boolean = false,
    /** Why the device no longer gives the file. */
    val offerEnded: String? = null,
    /** The app it was imported from while its files are still that app's; empty for one without a name. */
    val borrowedFrom: String? = null,
) {
    val isTorrent: Boolean get() = torrent != null
    /** A torrent from an app that may still write to its files, which can't be seen here. */
    val usedOutOfSight: Boolean get() = isTorrent && (borrowedFrom == "" || borrowedFrom == "Flud")
    /** Whole on the disk and not a folder of files. */
    val isOneFile: Boolean get() =
        (status == DownloadStatus.COMPLETED || status == DownloadStatus.SEEDING) && fileRef != null && (torrent == null || torrent.files == 1u)
    /** A device gave it and wouldn't give it again. */
    val givenOnce: Boolean get() = fromDevice != null && status == DownloadStatus.COMPLETED
    /** It waits for the network, or its sharing does; `DownloadController.holds` says for which. */
    val mayBeHeld: Boolean get() = status == DownloadStatus.WAITING_NETWORK || status == DownloadStatus.COMPLETED && torrent?.shareWaits == true
    /** It has its own network rule, which counts only until it is downloaded. */
    val followsOwnRule: Boolean get() = allowedNetworks != null && status != DownloadStatus.COMPLETED && !status.isSeeding
    val category: FileCategory get() = FileNames.categoryOf(fileName, mimeType)
    val segmentStates: List<SegmentState> get() = SegmentState.decodeAll(segments)
    val progress: Float get() = if (totalBytes > 0) (downloadedBytes.toFloat() / totalBytes).coerceIn(0f, 1f) else 0f
    val checksumVerified: Boolean? get() =
        if (checksumExpected.isNullOrBlank() || checksumActual == null) null
        else checksumExpected.trim().equals(checksumActual, ignoreCase = true)
}

/**
 * A quality of a video page: its formats by id, or for a list entry (empty [video]) a height cap picked when it
 * starts, with [vcodec] "audio" for sound alone.
 */
data class PageChoice(
    val video: String,
    val audio: List<String> = emptyList(),
    val subtitles: List<String> = emptyList(),
    val height: Int? = null,
    val vcodec: String? = null,
)
