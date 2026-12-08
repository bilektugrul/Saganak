package dev.saganak.data

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import org.json.JSONObject

class DownloadDb(context: Context) : SQLiteOpenHelper(context, "downloads.db", null, VERSION) {

    override fun onConfigure(db: SQLiteDatabase) {
        db.enableWriteAheadLogging()
    }

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL,
                final_url TEXT,
                file_name TEXT NOT NULL,
                user_named INTEGER NOT NULL DEFAULT 0,
                mime_type TEXT,
                total_bytes INTEGER NOT NULL DEFAULT -1,
                downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                resume_support TEXT NOT NULL,
                probed INTEGER NOT NULL DEFAULT 0,
                etag TEXT,
                last_modified TEXT,
                connections INTEGER NOT NULL DEFAULT 8,
                speed_limit INTEGER NOT NULL DEFAULT 0,
                wifi_only INTEGER NOT NULL DEFAULT 0,
                storage_kind TEXT NOT NULL,
                dir_ref TEXT,
                sub_dir TEXT,
                category_subfolder INTEGER NOT NULL DEFAULT 0,
                part_ref TEXT,
                file_ref TEXT,
                segments TEXT,
                options TEXT,
                checksum_type TEXT,
                checksum_expected TEXT,
                checksum_actual TEXT,
                error_kind TEXT,
                error_message TEXT,
                scheduled_at INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL,
                finished_at INTEGER NOT NULL DEFAULT 0,
                active_ms INTEGER NOT NULL DEFAULT 0
            )
            """.trimIndent()
        )
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
        if (oldVersion < 2) db.execSQL("ALTER TABLE downloads ADD COLUMN active_ms INTEGER NOT NULL DEFAULT 0")
    }

    fun loadAll(): List<DownloadItem> =
        readableDatabase.query("downloads", null, null, null, null, null, "created_at DESC").use { c ->
            buildList { while (c.moveToNext()) add(c.toItem()) }
        }

    fun insert(item: DownloadItem): Long = writableDatabase.insertOrThrow("downloads", null, item.toValues())

    fun update(item: DownloadItem) {
        writableDatabase.update("downloads", item.toValues(), "id = ?", arrayOf(item.id.toString()))
    }

    fun delete(ids: Collection<Long>) {
        if (ids.isEmpty()) return
        writableDatabase.delete("downloads", "id IN (${ids.joinToString(",")})", null)
    }

    private fun DownloadItem.toValues() = ContentValues().apply {
        put("url", url)
        put("final_url", finalUrl)
        put("file_name", fileName)
        put("user_named", userNamed.toInt())
        put("mime_type", mimeType)
        put("total_bytes", totalBytes)
        put("downloaded_bytes", downloadedBytes)
        put("status", status.name)
        put("resume_support", resumeSupport.name)
        put("probed", probed.toInt())
        put("etag", etag)
        put("last_modified", lastModified)
        put("connections", connections)
        put("speed_limit", speedLimit)
        put("wifi_only", wifiOnly.toInt())
        put("storage_kind", storageKind.name)
        put("dir_ref", dirRef)
        put("sub_dir", subDir)
        put("category_subfolder", categorySubfolder.toInt())
        put("part_ref", partRef)
        put("file_ref", fileRef)
        put("segments", segments)
        put("options", options.toJson())
        put("checksum_type", checksumType?.name)
        put("checksum_expected", checksumExpected)
        put("checksum_actual", checksumActual)
        put("error_kind", errorKind?.name)
        put("error_message", errorMessage)
        put("scheduled_at", scheduledAt)
        put("created_at", createdAt)
        put("finished_at", finishedAt)
        put("active_ms", activeMs)
    }

    private fun Cursor.toItem() = DownloadItem(
        id = long("id"),
        url = str("url")!!,
        finalUrl = str("final_url"),
        fileName = str("file_name")!!,
        userNamed = long("user_named") != 0L,
        mimeType = str("mime_type"),
        totalBytes = long("total_bytes"),
        downloadedBytes = long("downloaded_bytes"),
        status = enumOr(str("status"), DownloadStatus.PAUSED),
        resumeSupport = enumOr(str("resume_support"), ResumeSupport.UNKNOWN),
        probed = long("probed") != 0L,
        etag = str("etag"),
        lastModified = str("last_modified"),
        connections = long("connections").toInt(),
        speedLimit = long("speed_limit"),
        wifiOnly = long("wifi_only") != 0L,
        storageKind = enumOr(str("storage_kind"), StorageKind.DEFAULT),
        dirRef = str("dir_ref"),
        subDir = str("sub_dir"),
        categorySubfolder = long("category_subfolder") != 0L,
        partRef = str("part_ref"),
        fileRef = str("file_ref"),
        segments = str("segments"),
        options = optionsFromJson(str("options")),
        checksumType = str("checksum_type")?.let { n -> ChecksumType.entries.firstOrNull { it.name == n } },
        checksumExpected = str("checksum_expected"),
        checksumActual = str("checksum_actual"),
        errorKind = str("error_kind")?.let { n -> ErrorKind.entries.firstOrNull { it.name == n } },
        errorMessage = str("error_message"),
        scheduledAt = long("scheduled_at"),
        createdAt = long("created_at"),
        finishedAt = long("finished_at"),
        activeMs = long("active_ms"),
    )

    private fun Cursor.str(col: String): String? = getColumnIndexOrThrow(col).let { if (isNull(it)) null else getString(it) }
    private fun Cursor.long(col: String): Long = getLong(getColumnIndexOrThrow(col))
    private fun Boolean.toInt() = if (this) 1 else 0

    private inline fun <reified E : Enum<E>> enumOr(name: String?, fallback: E): E =
        enumValues<E>().firstOrNull { it.name == name } ?: fallback

    companion object {
        private const val VERSION = 2

        fun RequestOptions.toJson(): String = JSONObject().apply {
            userAgent?.let { put("ua", it) }
            referer?.let { put("referer", it) }
            cookies?.let { put("cookies", it) }
            basicAuth?.let { put("auth", it) }
            if (headers.isNotEmpty()) put("headers", JSONObject(headers))
        }.toString()

        fun optionsFromJson(text: String?): RequestOptions {
            if (text.isNullOrBlank()) return RequestOptions()
            return runCatching {
                val o = JSONObject(text)
                val h = o.optJSONObject("headers")
                RequestOptions(
                    userAgent = o.optString("ua").ifBlank { null },
                    referer = o.optString("referer").ifBlank { null },
                    cookies = o.optString("cookies").ifBlank { null },
                    basicAuth = o.optString("auth").ifBlank { null },
                    headers = h?.keys()?.asSequence()?.associateWith { h.getString(it) } ?: emptyMap(),
                )
            }.getOrDefault(RequestOptions())
        }
    }
}
