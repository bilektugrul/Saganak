package dev.saganak.engine

/** [SegmentedDownloader]'ın günlüğe yazılabilecek olayları. [segment] parçanın başlangıç baytıdır. */
sealed interface EngineEvent {
    data class ConnectionOpened(val segment: Long, val code: Int) : EngineEvent
    data class SegmentSplit(val segment: Long, val newSegment: Long, val newEnd: Long) : EngineEvent
    data class ConnectionRefused(val segment: Long, val message: String, val open: Int, val retryInMs: Long) : EngineEvent
    data class ServerLimit(val limit: Int) : EngineEvent
    /** Sunucu aralıklı istekleri kısıyor: düz istek [plainRate], aralıklı bağlantı başına [rangedRate] bayt/sn. */
    data class RangeThrottled(val plainRate: Long, val rangedRate: Long) : EngineEvent
    /** Sunucu istek sınırı koydu: istekler arasına [intervalMs] konuldu, [retryInMs] sonra devam edilecek. */
    data class RequestLimit(val intervalMs: Long, val connections: Int, val retryInMs: Long, val message: String) : EngineEvent
    /** [host] istek sınırı koydu; parçalar [retryInMs] boyunca yasağı olmayan [free] yansılardan indirilecek. */
    data class MirrorLimited(val host: String, val retryInMs: Long, val free: List<String>, val message: String) : EngineEvent
    /** [host] yansısının yasağı bitti, yeniden kullanılıyor. */
    data class MirrorRecovered(val host: String) : EngineEvent
    /** Sunucu dilim yerine sayfa verdiği için istek başına dilim [size] bayta indi. */
    data class ChunkShrunk(val size: Long) : EngineEvent
    data class SegmentRetry(val segment: Long, val message: String, val attempt: Int, val maxAttempts: Int) : EngineEvent
    /** Akıştaki [count] parça ([seconds] saniye) inemediği için atlanarak birleştirildi. */
    data class SegmentsSkipped(val count: Int, val seconds: Double) : EngineEvent
    data object RestartingFromZero : EngineEvent
    data class CheckpointFailed(val message: String) : EngineEvent
}
