package dev.saganak.data


enum class LogLevel { DEBUG, INFO, WARN, ERROR }

enum class LogCategory { QUEUE, PROBE, CONNECTION, HTTP, NETWORK, STORAGE, SYSTEM, TORRENT }

data class LogEntry(
    val id: Long,
    val time: Long,
    val level: LogLevel,
    val category: LogCategory,
    val downloadId: Long?,
    val title: String?,
    val message: String,
    val detail: String?,
    val repeat: Int,
)

data class LogFilter(
    val downloadId: Long? = null,
    val minLevel: LogLevel = LogLevel.DEBUG,
    val search: String = "",
    val limit: Int = 2_000,
)
