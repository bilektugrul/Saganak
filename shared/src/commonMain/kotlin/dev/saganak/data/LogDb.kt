package dev.saganak.data

import androidx.sqlite.SQLiteConnection
import androidx.sqlite.SQLiteDriver
import androidx.sqlite.execSQL

enum class LogLevel { DEBUG, INFO, WARN, ERROR }

enum class LogCategory { QUEUE, PROBE, CONNECTION, HTTP, NETWORK, STORAGE, SYSTEM }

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

/** Günlük indirme ve istatistik veritabanlarından ayrı tutulur. */
class LogDb(driver: SQLiteDriver, path: String) : SqlDatabase(driver, path, 1) {

    override fun onCreate(db: SQLiteConnection) {
        db.execSQL(
            """
            CREATE TABLE logs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                time INTEGER NOT NULL,
                level INTEGER NOT NULL,
                category TEXT NOT NULL,
                download_id INTEGER,
                title TEXT,
                message TEXT NOT NULL,
                detail TEXT,
                repeat INTEGER NOT NULL DEFAULT 1
            )
            """.trimIndent()
        )
        db.execSQL("CREATE INDEX logs_time ON logs (time)")
        db.execSQL("CREATE INDEX logs_download ON logs (download_id, time)")
    }

    /** Yeni satırlar eklenir, [repeats] (satır kimliği → ek tekrar) güncellenir; eklenenlerin kimlikleri döner. */
    fun write(entries: List<LogEntry>, repeats: Map<Long, Int>): List<Long> = transaction { db ->
        val ids = ArrayList<Long>(entries.size)
        for (e in entries) {
            ids += db.insert(
                "logs",
                linkedMapOf(
                    "time" to e.time,
                    "level" to e.level.ordinal,
                    "category" to e.category.name,
                    "download_id" to e.downloadId,
                    "title" to e.title,
                    "message" to e.message,
                    "detail" to e.detail,
                    "repeat" to e.repeat,
                ),
            )
        }
        for ((id, n) in repeats) db.exec("UPDATE logs SET repeat = repeat + ? WHERE id = ?", n, id)
        ids
    }

    fun query(filter: LogFilter): List<LogEntry> {
        val where = StringBuilder("level >= ?")
        val args = arrayListOf<Any?>(filter.minLevel.ordinal)
        if (filter.downloadId != null) {
            where.append(" AND download_id = ?")
            args.add(filter.downloadId)
        }
        val q = filter.search.trim()
        if (q.isNotEmpty()) {
            where.append(" AND (message LIKE ? OR title LIKE ? OR detail LIKE ?)")
            val like = "%$q%"
            args.addAll(listOf(like, like, like))
        }
        return use { db ->
            db.query("SELECT * FROM logs WHERE $where ORDER BY time DESC, id DESC LIMIT ${filter.limit}", *args.toTypedArray()) { it.entry() }
        }
    }

    fun prune(olderThan: Long, maxRows: Int) {
        use { db ->
            db.exec("DELETE FROM logs WHERE time < ?", olderThan)
            db.exec("DELETE FROM logs WHERE id NOT IN (SELECT id FROM logs ORDER BY id DESC LIMIT $maxRows)")
        }
    }

    fun clear(downloadId: Long?) {
        use { db ->
            if (downloadId == null) db.exec("DELETE FROM logs")
            else db.exec("DELETE FROM logs WHERE download_id = ?", downloadId)
        }
    }

    private fun Row.entry() = LogEntry(
        id = long("id"),
        time = long("time"),
        level = LogLevel.entries.getOrElse(int("level")) { LogLevel.INFO },
        category = runCatching { LogCategory.valueOf(str("category")!!) }.getOrDefault(LogCategory.SYSTEM),
        downloadId = longOrNull("download_id"),
        title = str("title"),
        message = str("message").orEmpty(),
        detail = str("detail"),
        repeat = int("repeat"),
    )
}
