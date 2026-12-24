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
    /** Whether this build can run yt-dlp here. */
    val supported: Boolean,
    val metered: Boolean,
) {
    val updateAvailable: Boolean get() = own && latest != null && version != null && latest != version
}

/** Installing yt-dlp, which goes on when the screen that asked for it closes. */
sealed interface YtdlpInstall {
    data object Idle : YtdlpInstall
    data class Running(val done: Long, val total: Long) : YtdlpInstall {
        /** The file is in; it is being checked and readied for its first use. */
        val preparing: Boolean get() = total > 0 && done >= total
    }
    data class Failed(val message: String) : YtdlpInstall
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
    supported = supported,
    metered = metered,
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

const val DefaultListTemplate = "{number} - {title}"
