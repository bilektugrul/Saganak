package dev.saganak.engine

/** A subtitle to embed in the file (a WebVTT or SRT file, or an HLS playlist of WebVTT segments). */
data class Subtitle(val url: String, val label: String? = null, val language: String? = null, val isDefault: Boolean = false)

/**
 * What to download from a stream. [video]: the address of the quality playlist, or if not found the quality matching
 * [videoBandwidth]; if neither, the best one. [audio]: names of audio tracks; all of them if null or none match. [subtitles]: subtitles to embed.
 */
data class StreamChoice(
    val video: String? = null,
    val videoBandwidth: Long = 0,
    val audio: List<String>? = null,
    val subtitles: List<Subtitle> = emptyList(),
) {
    val isDefault: Boolean get() = video == null && videoBandwidth == 0L && audio == null && subtitles.isEmpty()
}

object Hls {
    const val MIME = "application/vnd.apple.mpegurl"

    fun looksLikeHls(url: String, mimeType: String?): Boolean {
        val path = url.substringBefore('?').substringBefore('#').lowercase()
        val mime = mimeType?.lowercase().orEmpty()
        return path.endsWith(".m3u8") || path.endsWith(".m3u") || mime.contains("mpegurl")
    }
}

object Dash {
    const val MIME = "application/dash+xml"

    fun looksLikeDash(url: String, mimeType: String?): Boolean {
        val path = url.substringBefore('?').substringBefore('#').lowercase()
        return path.endsWith(".mpd") || mimeType?.lowercase().orEmpty().contains("dash+xml")
    }
}
