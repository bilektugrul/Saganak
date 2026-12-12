package dev.saganak.data

import androidx.sqlite.driver.bundled.BundledSQLiteDriver
import androidx.sqlite.execSQL
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class DatabaseTest {

    private val dir = Files.createTempDirectory("saganak-db")
    private fun path(name: String) = dir.resolve(name).toString()

    @Test fun downloadsRoundTrip() {
        val db = DownloadDb(BundledSQLiteDriver(), path("downloads.db"))
        val item = DownloadItem(
            url = "https://example.com/a.mkv", fileName = "a.mkv", totalBytes = 1000, status = DownloadStatus.PAUSED,
            resumeSupport = ResumeSupport.SUPPORTED, avoidMetered = true, allowedNetworks = setOf(NetType.WIFI),
            options = RequestOptions(userAgent = "UA", cookies = "a=1; b=2", headers = mapOf("X-Test" to "1")),
            checksumType = ChecksumType.SHA256, errorKind = ErrorKind.CHALLENGE, errorMessage = "HTTP 403",
        )
        val id = db.insert(item)
        assertTrue(id > 0)
        val loaded = db.loadAll().single()
        assertEquals(item.copy(id = id), loaded)

        db.update(loaded.copy(downloadedBytes = 500, finalUrl = null, errorKind = null))
        val updated = db.loadAll().single()
        assertEquals(500, updated.downloadedBytes)
        assertNull(updated.errorKind)

        db.delete(listOf(id))
        assertTrue(db.loadAll().isEmpty())
    }

    @Test fun oldOptionsJsonIsRead() {
        val o = DownloadDb.optionsFromJson("""{"ua":"Mozilla","cookies":"cf_clearance=x","headers":{"Accept":"*/*"}}""")
        assertEquals(RequestOptions(userAgent = "Mozilla", cookies = "cf_clearance=x", headers = mapOf("Accept" to "*/*")), o)
        assertEquals(o, DownloadDb.optionsFromJson(with(DownloadDb) { o.toJson() }))
    }

    @Test fun upgradesVersionOneDatabase() {
        val file = path("old.db")
        BundledSQLiteDriver().open(file).apply {
            execSQL(
                "CREATE TABLE downloads (id INTEGER PRIMARY KEY AUTOINCREMENT, url TEXT NOT NULL, final_url TEXT, file_name TEXT NOT NULL, " +
                    "user_named INTEGER NOT NULL DEFAULT 0, mime_type TEXT, total_bytes INTEGER NOT NULL DEFAULT -1, downloaded_bytes INTEGER NOT NULL DEFAULT 0, " +
                    "status TEXT NOT NULL, resume_support TEXT NOT NULL, probed INTEGER NOT NULL DEFAULT 0, etag TEXT, last_modified TEXT, " +
                    "connections INTEGER NOT NULL DEFAULT 8, speed_limit INTEGER NOT NULL DEFAULT 0, wifi_only INTEGER NOT NULL DEFAULT 0, " +
                    "storage_kind TEXT NOT NULL, dir_ref TEXT, sub_dir TEXT, category_subfolder INTEGER NOT NULL DEFAULT 0, part_ref TEXT, file_ref TEXT, " +
                    "segments TEXT, options TEXT, checksum_type TEXT, checksum_expected TEXT, checksum_actual TEXT, error_kind TEXT, error_message TEXT, " +
                    "scheduled_at INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, finished_at INTEGER NOT NULL DEFAULT 0)",
            )
            execSQL("INSERT INTO downloads (url, file_name, status, resume_support, storage_kind, created_at) VALUES ('https://x/y', 'y', 'COMPLETED', 'SUPPORTED', 'DEFAULT', 1)")
            execSQL("PRAGMA user_version = 1")
            close()
        }
        val item = DownloadDb(BundledSQLiteDriver(), file).loadAll().single()
        assertEquals("y", item.fileName)
        assertEquals(0, item.activeMs)
    }

    @Test fun logsWriteQueryAndPrune() {
        val db = LogDb(BundledSQLiteDriver(), path("logs.db"))
        val base = LogEntry(0, 1_000, LogLevel.INFO, LogCategory.QUEUE, 7, "a.mkv", "Başladı", null, 1)
        val ids = db.write(listOf(base, base.copy(time = 2_000, level = LogLevel.ERROR, message = "HTTP 403", downloadId = null)), emptyMap())
        db.write(emptyList(), mapOf(ids[0] to 2))
        val all = db.query(LogFilter())
        assertEquals(listOf("HTTP 403", "Başladı"), all.map { it.message })
        assertEquals(3, all.last().repeat)
        assertEquals(1, db.query(LogFilter(downloadId = 7)).size)
        assertEquals(1, db.query(LogFilter(minLevel = LogLevel.WARN)).size)
        assertEquals(1, db.query(LogFilter(search = "403")).size)
        db.prune(olderThan = 1_500, maxRows = 10)
        assertEquals(1, db.query(LogFilter()).size)
    }

    @Test fun trafficAccumulates() {
        val db = StatsDb(BundledSQLiteDriver(), path("stats.db"))
        db.addTraffic(listOf(TrafficRow(10, "a.com", 100, 5)))
        db.addTraffic(listOf(TrafficRow(10, "a.com", 50, 9), TrafficRow(11, "b.com", 1, 1)))
        assertEquals(setOf(TrafficRow(10, "a.com", 150, 9), TrafficRow(11, "b.com", 1, 1)), db.traffic(0).toSet())
        assertEquals(10L, db.firstHour())
        db.recordFile(FileRow("a.mkv", "a.com", "VIDEO", 10, 20, true, 30))
        assertEquals(1, db.files(0).size)
        db.clear()
        assertNull(db.firstHour())
    }
}
