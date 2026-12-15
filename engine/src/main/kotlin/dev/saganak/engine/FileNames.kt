package dev.saganak.engine

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.Charset
import java.nio.charset.StandardCharsets

enum class FileCategory { VIDEO, MUSIC, DOCUMENT, ARCHIVE, APP, IMAGE, OTHER }

object FileNames {

    private val INVALID = Regex("[\\\\/:*?\"<>|\\u0000-\\u001F]")
    const val MAX_NAME_BYTES = 200

    private val MIME_TO_EXT = mapOf(
        "application/pdf" to "pdf",
        "application/zip" to "zip",
        "application/x-zip-compressed" to "zip",
        "application/x-rar-compressed" to "rar",
        "application/vnd.rar" to "rar",
        "application/x-7z-compressed" to "7z",
        "application/gzip" to "gz",
        "application/x-tar" to "tar",
        "application/vnd.android.package-archive" to "apk",
        "application/json" to "json",
        "application/xml" to "xml",
        "application/msword" to "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" to "docx",
        "application/vnd.ms-excel" to "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" to "xlsx",
        "application/vnd.ms-powerpoint" to "ppt",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" to "pptx",
        "application/epub+zip" to "epub",
        "application/x-iso9660-image" to "iso",
        "application/x-bittorrent" to "torrent",
        "text/plain" to "txt",
        "text/html" to "html",
        "text/csv" to "csv",
        "image/jpeg" to "jpg",
        "image/png" to "png",
        "image/gif" to "gif",
        "image/webp" to "webp",
        "image/avif" to "avif",
        "image/svg+xml" to "svg",
        "image/heic" to "heic",
        "video/mp4" to "mp4",
        "video/webm" to "webm",
        "video/x-matroska" to "mkv",
        "video/quicktime" to "mov",
        "video/x-msvideo" to "avi",
        "video/3gpp" to "3gp",
        "audio/mpeg" to "mp3",
        "audio/mp4" to "m4a",
        "audio/aac" to "aac",
        "audio/ogg" to "ogg",
        "audio/opus" to "opus",
        "audio/flac" to "flac",
        "audio/wav" to "wav",
        "audio/x-wav" to "wav",
    )

    private val EXT_CATEGORY: Map<String, FileCategory> = buildMap {
        listOf("mp4", "mkv", "webm", "avi", "mov", "wmv", "flv", "m4v", "3gp", "ts", "mpg", "mpeg", "m3u8")
            .forEach { put(it, FileCategory.VIDEO) }
        listOf("mp3", "m4a", "aac", "ogg", "opus", "flac", "wav", "wma", "amr", "mid", "midi")
            .forEach { put(it, FileCategory.MUSIC) }
        listOf("pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "rtf", "odt", "ods", "odp", "epub", "mobi", "csv", "md", "json", "xml", "html", "htm")
            .forEach { put(it, FileCategory.DOCUMENT) }
        listOf("zip", "rar", "7z", "gz", "tar", "tgz", "bz2", "xz", "zst", "iso", "img", "dmg", "cab", "lz", "lzma")
            .forEach { put(it, FileCategory.ARCHIVE) }
        listOf("apk", "apks", "xapk", "apkm", "aab", "exe", "msi", "deb", "rpm", "appimage", "jar")
            .forEach { put(it, FileCategory.APP) }
        listOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "heic", "heif", "avif", "tiff", "tif", "ico", "raw")
            .forEach { put(it, FileCategory.IMAGE) }
    }

    fun extensionOf(name: String): String {
        val dot = name.lastIndexOf('.')
        return if (dot <= 0 || dot == name.length - 1) "" else name.substring(dot + 1).lowercase()
    }

    fun baseNameOf(name: String): String {
        val dot = name.lastIndexOf('.')
        return if (dot <= 0) name else name.substring(0, dot)
    }

    fun extensionForMime(mime: String?): String? {
        if (mime == null) return null
        return MIME_TO_EXT[mime.substringBefore(';').trim().lowercase()]
    }

    fun categoryOf(name: String, mime: String? = null): FileCategory {
        EXT_CATEGORY[extensionOf(name)]?.let { return it }
        val m = mime?.lowercase().orEmpty()
        return when {
            m.startsWith("video/") -> FileCategory.VIDEO
            m.startsWith("audio/") -> FileCategory.MUSIC
            m.startsWith("image/") -> FileCategory.IMAGE
            m.startsWith("text/") -> FileCategory.DOCUMENT
            m == "application/vnd.android.package-archive" -> FileCategory.APP
            else -> FileCategory.OTHER
        }
    }

    /** Makes a name that is safe for file systems (valid on FAT, exFAT and ext4 alike). */
    fun sanitize(raw: String, fallback: String = "download"): String {
        var name = raw.replace(INVALID, "_").trim().trim('.').trim()
        // Collapse runs of spaces and underscores
        name = name.replace(Regex("\\s{2,}"), " ")
        if (name.isEmpty()) name = fallback
        // Byte limit (UTF-8): shorten while keeping the extension
        if (name.toByteArray(StandardCharsets.UTF_8).size > MAX_NAME_BYTES) {
            val ext = extensionOf(name)
            var base = baseNameOf(name)
            val extPart = if (ext.isNotEmpty()) ".$ext" else ""
            while ((base + extPart).toByteArray(StandardCharsets.UTF_8).size > MAX_NAME_BYTES && base.isNotEmpty()) {
                base = base.dropLast(1)
            }
            name = base + extPart
        }
        return name
    }

    /** RFC 6266 / RFC 5987 Content-Disposition parser. */
    fun fromContentDisposition(header: String?): String? {
        if (header.isNullOrBlank()) return null
        val params = parseParams(header)
        params["filename*"]?.let { ext ->
            // charset'lang'value
            val parts = ext.split('\'', limit = 3)
            if (parts.size == 3) {
                val charset = runCatching { Charset.forName(parts[0].ifBlank { "UTF-8" }) }.getOrDefault(StandardCharsets.UTF_8)
                val decoded = runCatching { percentDecode(parts[2], charset) }.getOrNull()
                if (!decoded.isNullOrBlank()) return decoded
            }
        }
        params["filename"]?.let { name ->
            if (name.isNotBlank()) {
                // Some servers send UTF-8 bytes as ISO-8859-1; try to fix that
                val fixed = runCatching {
                    val bytes = name.toByteArray(StandardCharsets.ISO_8859_1)
                    val utf = String(bytes, StandardCharsets.UTF_8)
                    if (utf.contains('�')) name else utf
                }.getOrDefault(name)
                return if (fixed.contains('%')) runCatching { percentDecode(fixed, StandardCharsets.UTF_8) }.getOrDefault(fixed) else fixed
            }
        }
        return null
    }

    private fun parseParams(header: String): Map<String, String> {
        val result = LinkedHashMap<String, String>()
        var i = header.indexOf(';')
        if (i < 0) return result
        val s = header
        i++
        while (i < s.length) {
            while (i < s.length && (s[i] == ' ' || s[i] == ';')) i++
            val keyStart = i
            while (i < s.length && s[i] != '=' && s[i] != ';') i++
            val key = s.substring(keyStart, i).trim().lowercase()
            if (i >= s.length || s[i] == ';') { continue }
            i++ // '='
            while (i < s.length && s[i] == ' ') i++
            val value: String
            if (i < s.length && s[i] == '"') {
                i++
                val sb = StringBuilder()
                while (i < s.length && s[i] != '"') {
                    if (s[i] == '\\' && i + 1 < s.length) i++
                    sb.append(s[i]); i++
                }
                i++ // closing quote
                value = sb.toString()
            } else {
                val vs = i
                while (i < s.length && s[i] != ';') i++
                value = s.substring(vs, i).trim()
            }
            if (key.isNotEmpty() && !result.containsKey(key)) result[key] = value
        }
        return result
    }

    private fun percentDecode(text: String, charset: Charset): String =
        URLDecoder.decode(text.replace("+", "%2B"), charset.name())

    /** Extracts a file name from the URL path. */
    fun fromUrl(url: String): String? {
        val path = runCatching { URI(url).rawPath }.getOrNull()
            ?: url.substringBefore('?').substringBefore('#').substringAfter("://").substringAfter('/', "")
        val last = path.trimEnd('/').substringAfterLast('/')
        if (last.isBlank()) return null
        return runCatching { percentDecode(last, StandardCharsets.UTF_8) }.getOrDefault(last)
    }

    /** Picks the best file name from the header, the URL and the MIME type. */
    fun resolve(contentDisposition: String?, url: String, mime: String?): String {
        val candidate = fromContentDisposition(contentDisposition) ?: fromUrl(url)
        val hostFallback = runCatching { URI(url).host }.getOrNull()?.ifBlank { null } ?: "download"
        var name = sanitize(candidate ?: hostFallback, hostFallback)
        val mimeExt = extensionForMime(mime)
        val ext = extensionOf(name)
        if (mimeExt != null && (ext.isEmpty() || ext.length > 6 || !ext.all { it.isLetterOrDigit() })) {
            name = "$name.$mimeExt"
        }
        return name
    }

    /** On a conflict produces "name (1).ext", "name (2).ext" ... */
    fun uniqueName(desired: String, exists: (String) -> Boolean): String {
        if (!exists(desired)) return desired
        val ext = extensionOf(desired)
        val base = baseNameOf(desired)
        val suffix = if (ext.isNotEmpty()) ".$ext" else ""
        for (n in 1..9999) {
            val candidate = "$base ($n)$suffix"
            if (!exists(candidate)) return candidate
        }
        return "$base (${System.currentTimeMillis()})$suffix"
    }
}
