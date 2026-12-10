package dev.saganak.engine

/** [SegmentedDownloader]'ın günlüğe yazılabilecek olayları. [segment] parçanın başlangıç baytıdır. */
sealed interface EngineEvent {
    data class ConnectionOpened(val segment: Long, val code: Int) : EngineEvent
    data class SegmentSplit(val segment: Long, val newSegment: Long, val newEnd: Long) : EngineEvent
    data class ConnectionRefused(val segment: Long, val message: String, val open: Int, val retryInMs: Long) : EngineEvent
    data class ServerLimit(val limit: Int) : EngineEvent
    /** Sunucu istek sınırı koydu: istekler arasına [intervalMs] konuldu, [retryInMs] sonra devam edilecek. */
    data class RequestLimit(val intervalMs: Long, val connections: Int, val retryInMs: Long, val message: String) : EngineEvent
    data class SegmentRetry(val segment: Long, val message: String, val attempt: Int, val maxAttempts: Int) : EngineEvent
    /** Akış listesindeki [count] parça sunucuda yok ve atlandı; [tail] ise hepsi listenin sonunda ([seconds] saniye). */
    data class SegmentsMissing(val count: Int, val tail: Boolean, val seconds: Double) : EngineEvent
    data object RestartingFromZero : EngineEvent
    data class CheckpointFailed(val message: String) : EngineEvent
}
