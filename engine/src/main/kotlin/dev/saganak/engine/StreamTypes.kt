package dev.saganak.engine

/** State of a stream segment: [DONE] waits in its own file to be merged, [MERGED] has been added to the main file. */
enum class StreamSegmentStatus { PENDING, DOWNLOADING, DONE, MERGED, FAILED, SKIPPED }

/** A segment on the Stream Management screen; [start] and [duration] in seconds, [error] is the server's error code. */
data class StreamSegmentInfo(
    val index: Int,
    val start: Double,
    val duration: Double,
    val status: StreamSegmentStatus,
    val bytes: Long,
    val error: String?,
    /** Host of the server that delivered the segment in this session; null if not known. */
    val source: String? = null,
)

/**
 * A server that stream segments come from. [segments], [bytes], [refused] (request limit responses) and [errors] count
 * this session; [waitingMs] is how long its ban still lasts, [limit] and [intervalMs] are its learned request limit.
 */
data class StreamSourceInfo(
    val host: String,
    val segments: Int,
    val bytes: Long,
    val active: Int,
    val refused: Int,
    val errors: Int,
    val lastError: String?,
    val waitingMs: Long,
    val limit: Int,
    val intervalMs: Long,
)
