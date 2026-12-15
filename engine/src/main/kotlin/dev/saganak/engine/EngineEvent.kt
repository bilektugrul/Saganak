package dev.saganak.engine

/** Events of [SegmentedDownloader] that can be written to the log. [segment] is the segment's start byte. */
sealed interface EngineEvent {
    data class ConnectionOpened(val segment: Long, val code: Int) : EngineEvent
    data class SegmentSplit(val segment: Long, val newSegment: Long, val newEnd: Long) : EngineEvent
    data class ConnectionRefused(val segment: Long, val message: String, val open: Int, val retryInMs: Long) : EngineEvent
    data class ServerLimit(val limit: Int) : EngineEvent
    /** The server throttles ranged requests: plain request [plainRate], per ranged connection [rangedRate] bytes/s. */
    data class RangeThrottled(val plainRate: Long, val rangedRate: Long) : EngineEvent
    /** The server limited requests: [intervalMs] was put between requests, continuing in [retryInMs]. */
    data class RequestLimit(val intervalMs: Long, val connections: Int, val retryInMs: Long, val message: String) : EngineEvent
    /** [host] limited requests; segments come from the unrestricted [free] mirrors for [retryInMs]. */
    data class MirrorLimited(val host: String, val retryInMs: Long, val free: List<String>, val message: String) : EngineEvent
    /** The ban on mirror [host] ended; it's used again. */
    data class MirrorRecovered(val host: String) : EngineEvent
    /** The server sent a page instead of a slice, so the slice per request shrank to [size] bytes. */
    data class ChunkShrunk(val size: Long) : EngineEvent
    data class SegmentRetry(val segment: Long, val message: String, val attempt: Int, val maxAttempts: Int) : EngineEvent
    /** [count] segments ([seconds] seconds) of the stream couldn't be downloaded and were skipped while merging. */
    data class SegmentsSkipped(val count: Int, val seconds: Double) : EngineEvent
    data object RestartingFromZero : EngineEvent
    data class CheckpointFailed(val message: String) : EngineEvent
}
