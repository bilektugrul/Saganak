package dev.saganak.data

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper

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
class LogDb(context: Context) : SQLiteOpenHelper(context, "logs.db", null, 1) {

    override fun onConfigure(db: SQLiteDatabase) {
        db.enableWriteAheadLogging()
    }

    override fun onCreate(db: SQLiteDatabase) {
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

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit

    /** Yeni satırlar eklenir, [repeats] (satır kimliği → ek tekrar) güncellenir; eklenenlerin kimlikleri döner. */
    fun write(entries: List<LogEntry>, repeats: Map<Long, Int>): List<Long> {
        val db = writableDatabase
        val ids = ArrayList<Long>(entries.size)
        db.beginTransaction()
        try {
            for (e in entries) {
                val cv = ContentValues().apply {
                    put("time", e.time)
                    put("level", e.level.ordinal)
                    put("category", e.category.name)
                    if (e.downloadId != null) put("download_id", e.downloadId) else putNull("download_id")
                    put("title", e.title)
                    put("message", e.message)
                    put("detail", e.detail)
                    put("repeat", e.repeat)
                }
                ids += db.insert("logs", null, cv)
            }
            for ((id, n) in repeats) {
                db.execSQL("UPDATE logs SET repeat = repeat + ? WHERE id = ?", arrayOf<Any>(n, id))
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
        return ids
    }

    fun query(filter: LogFilter): List<LogEntry> {
        val where = StringBuilder("level >= ?")
        val args = arrayListOf(filter.minLevel.ordinal.toString())
        if (filter.downloadId != null) {
            where.append(" AND download_id = ?")
            args += filter.downloadId.toString()
        }
        val q = filter.search.trim()
        if (q.isNotEmpty()) {
            where.append(" AND (message LIKE ? OR title LIKE ? OR detail LIKE ?)")
            val like = "%$q%"
            args += listOf(like, like, like)
        }
        return readableDatabase.query(
            "logs", null, where.toString(), args.toTypedArray(), null, null, "time DESC, id DESC", filter.limit.toString(),
        ).use { c -> buildList { while (c.moveToNext()) add(c.entry()) } }
    }

    fun prune(olderThan: Long, maxRows: Int) {
        val db = writableDatabase
        db.delete("logs", "time < ?", arrayOf(olderThan.toString()))
        db.execSQL("DELETE FROM logs WHERE id NOT IN (SELECT id FROM logs ORDER BY id DESC LIMIT $maxRows)")
    }

    fun clear(downloadId: Long?) {
        if (downloadId == null) writableDatabase.delete("logs", null, null)
        else writableDatabase.delete("logs", "download_id = ?", arrayOf(downloadId.toString()))
    }

    private fun Cursor.entry() = LogEntry(
        id = getLong(getColumnIndexOrThrow("id")),
        time = getLong(getColumnIndexOrThrow("time")),
        level = LogLevel.entries.getOrElse(getInt(getColumnIndexOrThrow("level"))) { LogLevel.INFO },
        category = runCatching { LogCategory.valueOf(getString(getColumnIndexOrThrow("category"))) }.getOrDefault(LogCategory.SYSTEM),
        downloadId = getColumnIndexOrThrow("download_id").let { if (isNull(it)) null else getLong(it) },
        title = getString(getColumnIndexOrThrow("title")),
        message = getString(getColumnIndexOrThrow("message")),
        detail = getString(getColumnIndexOrThrow("detail")),
        repeat = getInt(getColumnIndexOrThrow("repeat")),
    )
}
