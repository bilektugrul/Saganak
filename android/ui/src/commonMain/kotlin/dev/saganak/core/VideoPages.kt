package dev.saganak.core

import dev.saganak.core.ffi.FfiHelperStatus
import dev.saganak.core.ffi.FfiVideoPage
import dev.saganak.data.PageChoice

/** One line of a video page's quality list. */
data class VideoQuality(val label: String, val extension: String, val size: Long, val choice: PageChoice)

data class VideoSubtitle(val language: String, val name: String, val automatic: Boolean)

data class ListEntry(val url: String, val title: String, val durationSeconds: Long, val available: Boolean)

/** A video page read with yt-dlp, or a playlist or channel ([isList]). */
data class VideoPage(
    val isList: Boolean,
    val title: String,
    val channel: String?,
    val durationSeconds: Long,
    val live: Boolean,
    val chapters: Int,
    val qualities: List<VideoQuality>,
    val subtitles: List<VideoSubtitle>,
    val entries: List<ListEntry>,
    val count: Long,
)

/** yt-dlp on this device. */
data class HelperStatus(
    val installed: Boolean,
    val own: Boolean,
    val version: String?,
    val channel: String?,
    val latest: String?,
    val checkedAt: Long,
    val previous: String?,
    val diskBytes: Long,
) {
    val updateAvailable: Boolean get() = own && latest != null && version != null && latest != version
}

internal fun FfiVideoPage.toPage() = VideoPage(
    isList = kind == "list",
    title = title,
    channel = channel,
    durationSeconds = duration,
    live = live,
    chapters = chapters.toInt(),
    qualities = qualities.map { q ->
        VideoQuality(
            q.label, q.ext, q.size,
            PageChoice(q.source.video, q.source.audio, q.source.subtitles, q.source.height?.toInt(), q.source.vcodec),
        )
    },
    subtitles = subtitles.map { VideoSubtitle(it.language, it.name, it.automatic) },
    entries = entries.map { ListEntry(it.url, it.title, it.duration, it.available) },
    count = count,
)

internal fun FfiHelperStatus.toStatus() = HelperStatus(
    installed = installed,
    own = own,
    version = version,
    channel = channel,
    latest = latest,
    checkedAt = checkedAt,
    previous = previous,
    diskBytes = diskBytes.toLong(),
)

/** Heights the list mode offers after "Best"; then comes "Sound only". */
val ListHeights = listOf(2160, 1440, 1080, 720, 480, 360)

/** The quality a list entry is saved with: [quality] 0 is the best, then [ListHeights], then sound alone. */
fun listChoice(quality: Int, subtitles: List<String>) = PageChoice(
    video = "",
    subtitles = subtitles,
    height = ListHeights.getOrNull(quality - 1),
    vcodec = if (quality == ListHeights.size + 1) "audio" else null,
)

/** The file name [template] gives entry [index] of a list of [count]: {number}, {title}, {playlist}, {channel}. */
fun listFileName(template: String, page: VideoPage, index: Int, entry: ListEntry): String {
    val width = page.entries.size.coerceAtLeast(1).toString().length
    val pattern = template.ifBlank { DefaultListTemplate }
    return pattern
        .replace("{number}", (index + 1).toString().padStart(width, '0'))
        .replace("{title}", entry.title)
        .replace("{playlist}", page.title)
        .replace("{channel}", page.channel.orEmpty())
        .trim()
}

const val DefaultListTemplate = "{number} - {title}"
