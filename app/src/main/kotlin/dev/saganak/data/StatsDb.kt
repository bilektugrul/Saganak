package dev.saganak.data

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper

/** Saatlik, alan adı başına aktarılan bayt ve o saatteki en yüksek hız. [hour] UTC epoch saatidir. */
data class TrafficRow(val hour: Long, val domain: String, val bytes: Long, val peak: Long)

/** Biten ya da başarısız olan bir indirmenin özeti. */
data class FileRow(
    val name: String,
    val domain: String,
    val category: String,
    val size: Long,
    val activeMs: Long,
    val completed: Boolean,
    val finishedAt: Long,
)

/** İstatistikler indirme listesinden bağımsızdır: indirme silinse de kayıtlar kalır. */
class StatsDb(context: Context) : SQLiteOpenHelper(context, "stats.db", null, 1) {

    override fun onConfigure(db: SQLiteDatabase) {
        db.enableWriteAheadLogging()
    }

    override fun onCreate(db: SQLiteDatabase) {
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

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit

    fun addTraffic(rows: Collection<TrafficRow>) {
        val db = writableDatabase
        db.beginTransaction()
        try {
            for (r in rows) {
                // UPSERT (ON CONFLICT) Android 11 öncesi SQLite'ta yok
                db.execSQL(
                    "UPDATE traffic SET bytes = bytes + ?, peak = MAX(peak, ?) WHERE hour = ? AND domain = ?",
                    arrayOf<Any>(r.bytes, r.peak, r.hour, r.domain),
                )
                val changed = db.compileStatement("SELECT changes()").use { it.simpleQueryForLong() }
                if (changed == 0L) {
                    db.insert("traffic", null, ContentValues().apply {
                        put("hour", r.hour); put("domain", r.domain); put("bytes", r.bytes); put("peak", r.peak)
                    })
                }
            }
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    fun recordFile(row: FileRow) {
        writableDatabase.insert("files", null, ContentValues().apply {
            put("name", row.name)
            put("domain", row.domain)
            put("category", row.category)
            put("size", row.size)
            put("active_ms", row.activeMs)
            put("completed", if (row.completed) 1 else 0)
            put("finished_at", row.finishedAt)
        })
    }

    fun traffic(fromHour: Long): List<TrafficRow> =
        readableDatabase.rawQuery("SELECT hour, domain, bytes, peak FROM traffic WHERE hour >= ?", arrayOf(fromHour.toString())).use { c ->
            buildList { while (c.moveToNext()) add(TrafficRow(c.getLong(0), c.getString(1), c.getLong(2), c.getLong(3))) }
        }

    fun files(fromMillis: Long): List<FileRow> =
        readableDatabase.rawQuery(
            "SELECT name, domain, category, size, active_ms, completed, finished_at FROM files WHERE finished_at >= ?",
            arrayOf(fromMillis.toString()),
        ).use { c ->
            buildList {
                while (c.moveToNext()) {
                    add(FileRow(c.getString(0), c.getString(1), c.getString(2), c.getLong(3), c.getLong(4), c.getLong(5) != 0L, c.getLong(6)))
                }
            }
        }

    /** İlk kaydın saati; hiç kayıt yoksa null. */
    fun firstHour(): Long? =
        readableDatabase.rawQuery("SELECT MIN(hour) FROM traffic", null).use { c ->
            if (c.moveToFirst() && !c.isNull(0)) c.getLong(0) else null
        }

    fun clear() {
        writableDatabase.apply {
            delete("traffic", null, null)
            delete("files", null, null)
        }
    }
}
