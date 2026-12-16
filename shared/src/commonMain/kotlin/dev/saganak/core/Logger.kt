package dev.saganak.core

import dev.saganak.data.DownloadItem
import dev.saganak.data.LogCategory
import dev.saganak.data.LogEntry
import dev.saganak.data.LogFilter
import dev.saganak.data.LogLevel
import dev.saganak.engine.Format
import dev.saganak.resources.Res
import dev.saganak.resources.unit_hour
import dev.saganak.resources.unit_minute
import dev.saganak.resources.unit_second
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.StringResource
import java.io.File

/** The app log, kept by the Rust core: it folds repeats, hides link signatures and trims old lines. */
class Logger(private val platform: Platform, private val controller: DownloadController) {

    /** Increases with every write; screens refresh with it. */
    val version: StateFlow<Long> get() = controller.logVersion

    fun log(level: LogLevel, category: LogCategory, message: String, item: DownloadItem? = null, detail: String? = null) {
        if (platform.debug || level >= LogLevel.WARN) platform.debugLog(level, "[${category.name}] ${item?.id ?: "-"} $message")
        controller.log(level.name, category.name, message, item?.id ?: 0, detail)
    }

    fun log(
        level: LogLevel,
        category: LogCategory,
        res: StringResource,
        vararg args: Any?,
        item: DownloadItem? = null,
        detail: String? = null,
    ) = log(level, category, str(res, *args), item, detail)

    fun bytes(n: Long): String = Format.bytes(n)

    fun duration(seconds: Long): String = Format.duration(
        seconds, str(Res.string.unit_hour), str(Res.string.unit_minute), str(Res.string.unit_second),
    )

    suspend fun query(filter: LogFilter): List<LogEntry> = withContext(Dispatchers.IO) {
        controller.logs(filter.downloadId ?: 0, filter.minLevel.name, filter.search, filter.limit).map { e ->
            LogEntry(
                id = e.id,
                time = e.time,
                level = LogLevel.entries.firstOrNull { it.name == e.level } ?: LogLevel.INFO,
                category = LogCategory.entries.firstOrNull { it.name == e.category } ?: LogCategory.SYSTEM,
                downloadId = e.downloadId.takeIf { it > 0 },
                title = e.title,
                message = e.message,
                detail = e.detail,
                repeat = e.repeat,
            )
        }
    }

    /** Clears every line, or only [downloadId]'s. */
    fun clear(downloadId: Long? = null) = controller.clearLogs(downloadId ?: 0)

    /** Writes the records matching the filter to a plain text file (for sharing). */
    suspend fun export(filter: LogFilter, heading: String?): File = withContext(Dispatchers.IO) {
        val dir = File(platform.cacheDir, "logs").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val header = listOf("Sağanak ${platform.appVersion}", platform.systemInfo, "${heading ?: "-"} · ${filter.minLevel.name}+")
        File(controller.exportLogs(filter.downloadId ?: 0, filter.minLevel.name, filter.search, header, dir.path))
    }
}
