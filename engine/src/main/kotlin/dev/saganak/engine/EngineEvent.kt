package dev.saganak.engine

/** [SegmentedDownloader]'ın günlüğe yazılabilecek olayları. [segment] parçanın başlangıç baytıdır. */
sealed interface EngineEvent {
    data class ConnectionOpened(val segment: Long, val code: Int) : EngineEvent
    data class SegmentSplit(val segment: Long, val newSegment: Long, val newEnd: Long) : EngineEvent
    data class ConnectionRefused(val segment: Long, val message: String, val open: Int, val retryInMs: Long) : EngineEvent
    data class ServerLimit(val limit: Int) : EngineEvent
    data class SegmentRetry(val segment: Long, val message: String, val attempt: Int, val maxAttempts: Int) : EngineEvent
    data object RestartingFromZero : EngineEvent
    data class CheckpointFailed(val message: String) : EngineEvent
}
