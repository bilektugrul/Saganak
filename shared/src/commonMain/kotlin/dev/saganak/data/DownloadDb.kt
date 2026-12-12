package dev.saganak.data

import androidx.sqlite.SQLiteConnection
import androidx.sqlite.SQLiteDriver
import androidx.sqlite.execSQL
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put

class DownloadDb(driver: SQLiteDriver, path: String) : SqlDatabase(driver, path, VERSION) {

    override fun onCreate(db: SQLiteConnection) {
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
                networks TEXT,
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

    override fun onUpgrade(db: SQLiteConnection, oldVersion: Int, newVersion: Int) {
        if (oldVersion < 2) db.execSQL("ALTER TABLE downloads ADD COLUMN active_ms INTEGER NOT NULL DEFAULT 0")
        if (oldVersion < 3) db.execSQL("ALTER TABLE downloads ADD COLUMN networks TEXT")
    }

    fun loadAll(): List<DownloadItem> = use { it.query("SELECT * FROM downloads ORDER BY created_at DESC") { r -> r.toItem() } }

    fun insert(item: DownloadItem): Long = use { it.insert("downloads", item.toValues()) }

    fun update(item: DownloadItem) {
        use { it.update("downloads", item.toValues(), "id = ?", item.id) }
    }

    fun delete(ids: Collection<Long>) {
        if (ids.isEmpty()) return
        use { it.exec("DELETE FROM downloads WHERE id IN (${ids.joinToString(",")})") }
    }

    private fun DownloadItem.toValues(): Map<String, Any?> = linkedMapOf(
        "url" to url,
        "final_url" to finalUrl,
        "file_name" to fileName,
        "user_named" to userNamed,
        "mime_type" to mimeType,
        "total_bytes" to totalBytes,
        "downloaded_bytes" to downloadedBytes,
        "status" to status.name,
        "resume_support" to resumeSupport.name,
        "probed" to probed,
        "etag" to etag,
        "last_modified" to lastModified,
        "connections" to connections,
        "speed_limit" to speedLimit,
        "wifi_only" to avoidMetered,
        "networks" to allowedNetworks?.joinToString(",") { it.name },
        "storage_kind" to storageKind.name,
        "dir_ref" to dirRef,
        "sub_dir" to subDir,
        "category_subfolder" to categorySubfolder,
        "part_ref" to partRef,
        "file_ref" to fileRef,
        "segments" to segments,
        "options" to options.toJson(),
        "checksum_type" to checksumType?.name,
        "checksum_expected" to checksumExpected,
        "checksum_actual" to checksumActual,
        "error_kind" to errorKind?.name,
        "error_message" to errorMessage,
        "scheduled_at" to scheduledAt,
        "created_at" to createdAt,
        "finished_at" to finishedAt,
        "active_ms" to activeMs,
    )

    private fun Row.toItem() = DownloadItem(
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
        connections = int("connections"),
        speedLimit = long("speed_limit"),
        avoidMetered = long("wifi_only") != 0L,
        allowedNetworks = str("networks")?.let(::netTypesOf),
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

    private inline fun <reified E : Enum<E>> enumOr(name: String?, fallback: E): E =
        enumValues<E>().firstOrNull { it.name == name } ?: fallback

    companion object {
        private const val VERSION = 3

        fun RequestOptions.toJson(): String = buildJsonObject {
            userAgent?.let { put("ua", it) }
            referer?.let { put("referer", it) }
            cookies?.let { put("cookies", it) }
            basicAuth?.let { put("auth", it) }
            if (headers.isNotEmpty()) put("headers", JsonObject(headers.mapValues { JsonPrimitive(it.value) }))
        }.toString()

        fun optionsFromJson(text: String?): RequestOptions {
            if (text.isNullOrBlank()) return RequestOptions()
            return runCatching {
                val o = Json.parseToJsonElement(text).jsonObject
                fun opt(key: String) = o[key]?.jsonPrimitive?.contentOrNull?.ifBlank { null }
                RequestOptions(
                    userAgent = opt("ua"),
                    referer = opt("referer"),
                    cookies = opt("cookies"),
                    basicAuth = opt("auth"),
                    headers = o["headers"]?.jsonObject?.mapValues { it.value.jsonPrimitive.content } ?: emptyMap(),
                )
            }.getOrDefault(RequestOptions())
        }
    }
}
