package dev.saganak.engine

/** Whether the server supports resuming (HTTP Range). */
enum class ResumeSupport {
    SUPPORTED,
    NOT_SUPPORTED,
    UNKNOWN;

    val isResumable: Boolean get() = this == SUPPORTED
}

/** Bir URL'nin analiz sonucu. */
data class ProbeResult(
    val requestUrl: String,
    val finalUrl: String,
    val httpCode: Int,
    /** Total size in bytes; -1 if unknown. */
    val contentLength: Long,
    val resumeSupport: ResumeSupport,
    val fileName: String,
    val mimeType: String?,
    val etag: String?,
    val lastModified: String?,
    val contentEncoding: String?,
    /** If the server refused the requested identity but accepted another, that identity; the download must use it too. */
    val userAgent: String? = null,
    /**
     * The server returns a page instead of the file to requests for all of it or up to its end, but serves bounded ranges
     * (e.g. Google Drive's "quota exceeded" page); the file must be downloaded in bounded ranges.
     */
    val boundedRanges: Boolean = false,
    /** The server refused the request with the given Referer but served it without one; the download must not send it. */
    val droppedReferer: Boolean = false,
    /** The server refused the request without a referrer but took its own site as one; the download must send it. */
    val addedReferer: String? = null,
) {
    val sizeKnown: Boolean get() = contentLength >= 0

    /** Multi-connection download is only possible when the size is known and Range is supported. */
    val supportsSegmentation: Boolean
        get() = resumeSupport == ResumeSupport.SUPPORTED && sizeKnown && contentEncoding.isNullOrEmpty()
}

/** Request options: headers, credentials, user agent. */
data class RequestOptions(
    val userAgent: String? = null,
    val referer: String? = null,
    val cookies: String? = null,
    /** Basic auth in "user:password" form. */
    val basicAuth: String? = null,
    val headers: Map<String, String> = emptyMap(),
)

/**
 * Persistent state of a segment. [end] is inclusive; -1 if the size is unknown.
 * [position] is the absolute byte position to write next.
 */
data class SegmentState(
    val start: Long,
    val end: Long,
    val position: Long,
) {
    val done: Boolean get() = end >= 0 && position > end
    val downloaded: Long get() = position - start
    val remaining: Long get() = if (end < 0) Long.MAX_VALUE else (end - position + 1).coerceAtLeast(0)

    fun encode(): String = "$start:$end:$position"

    companion object {
        fun decode(text: String): SegmentState? {
            val p = text.split(':')
            if (p.size != 3) return null
            return SegmentState(p[0].toLongOrNull() ?: return null, p[1].toLongOrNull() ?: return null, p[2].toLongOrNull() ?: return null)
        }

        fun encodeAll(list: List<SegmentState>): String = list.joinToString(";") { it.encode() }
        fun decodeAll(text: String?): List<SegmentState> =
            text.orEmpty().split(';').filter { it.isNotBlank() }.mapNotNull { decode(it) }
    }
}

/** Task error kinds. The UI suggests the right action to the user by kind. */
sealed class DownloadError(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** Temporary network error; can be retried. */
    class Network(
        message: String,
        cause: Throwable? = null,
        val httpCode: Int = 0,
        /** The wait the server asked for with "Retry-After" (ms); 0 if none. */
        val retryAfterMs: Long = 0,
    ) : DownloadError(message, cause)

    /** The server returned a permanent error (403/404/410 ...). Usually the link has expired. */
    class Http(val code: Int, message: String) : DownloadError(message) {
        val linkExpired: Boolean get() = code == 401 || code == 403 || code == 404 || code == 410
    }

    /** A protection such as Cloudflare wants human verification (bot check). */
    class Challenge(val code: Int, message: String) : DownloadError(message)

    /** The file's download quota on the server is used up for now; the link still works. */
    class Quota(val code: Int, message: String) : DownloadError(message)

    /** The file on the server changed during the download (ETag/Last-Modified mismatch). */
    class FileChanged(message: String) : DownloadError(message)

    /** The server no longer supports Range; can't resume. */
    class ResumeUnsupported(message: String) : DownloadError(message)

    /** Disk write error (no space, no permission ...). */
    class Storage(message: String, cause: Throwable? = null) : DownloadError(message, cause)

    /** Other unexpected errors. */
    class Unknown(message: String, cause: Throwable? = null) : DownloadError(message, cause)

    val retryable: Boolean get() = this is Network
}
