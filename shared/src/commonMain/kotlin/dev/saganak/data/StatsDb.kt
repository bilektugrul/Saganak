package dev.saganak.data

import androidx.sqlite.SQLiteConnection
import androidx.sqlite.SQLiteDriver
import androidx.sqlite.execSQL

/** Bytes transferred per domain per hour, and the top speed in that hour. [hour] is the UTC epoch hour. */
data class TrafficRow(val hour: Long, val domain: String, val bytes: Long, val peak: Long)

/** Summary of a finished or failed download. */
data class FileRow(
    val name: String,
    val domain: String,
    val category: String,
    val size: Long,
    val activeMs: Long,
    val completed: Boolean,
    val finishedAt: Long,
)

/** Statistics are independent of the download list: records stay even if a download is deleted. */
class StatsDb(driver: SQLiteDriver, path: String) : SqlDatabase(driver, path, 1) {

    override fun onCreate(db: SQLiteConnection) {
        db.execSQL(
            """
            CREATE TABLE traffic (
                hour INTEGER NOT NULL,
                domain TEXT NOT NULL,
                bytes INTEGER NOT NULL,
                peak INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (hour, domain)
            )
            """.trimIndent()
        )
        db.execSQL(
            """
            CREATE TABLE files (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                domain TEXT NOT NULL,
                category TEXT NOT NULL,
                size INTEGER NOT NULL,
                active_ms INTEGER NOT NULL,
                completed INTEGER NOT NULL,
                finished_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL("CREATE INDEX files_finished ON files (finished_at)")
    }

    fun addTraffic(rows: Collection<TrafficRow>) {
        transaction { db ->
            for (r in rows) {
                // UPSERT (ON CONFLICT) isn't available in SQLite before Android 11
                db.exec("UPDATE traffic SET bytes = bytes + ?, peak = MAX(peak, ?) WHERE hour = ? AND domain = ?", r.bytes, r.peak, r.hour, r.domain)
                if (db.longOrNull("SELECT changes()") == 0L) {
                    db.insert("traffic", linkedMapOf("hour" to r.hour, "domain" to r.domain, "bytes" to r.bytes, "peak" to r.peak))
                }
            }
        }
    }

    fun recordFile(row: FileRow) {
        use { db ->
            db.insert(
                "files",
                linkedMapOf(
                    "name" to row.name,
                    "domain" to row.domain,
                    "category" to row.category,
                    "size" to row.size,
                    "active_ms" to row.activeMs,
                    "completed" to row.completed,
                    "finished_at" to row.finishedAt,
                ),
            )
        }
    }

    fun traffic(fromHour: Long): List<TrafficRow> = use { db ->
        db.query("SELECT hour, domain, bytes, peak FROM traffic WHERE hour >= ?", fromHour) { TrafficRow(it.long(0), it.str(1), it.long(2), it.long(3)) }
    }

    fun files(fromMillis: Long): List<FileRow> = use { db ->
        db.query("SELECT name, domain, category, size, active_ms, completed, finished_at FROM files WHERE finished_at >= ?", fromMillis) {
            FileRow(it.str(0), it.str(1), it.str(2), it.long(3), it.long(4), it.long(5) != 0L, it.long(6))
        }
    }

    /** Time of the first record; null if there are none. */
    fun firstHour(): Long? = use { it.longOrNull("SELECT MIN(hour) FROM traffic") }

    fun clear() {
        use { db ->
            db.exec("DELETE FROM traffic")
            db.exec("DELETE FROM files")
        }
    }
}
