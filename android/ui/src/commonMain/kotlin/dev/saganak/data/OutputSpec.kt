package dev.saganak.data

/**
 * How the file comes out: [container] ("MP4", "MKV", "M4A"…; null keeps the source's), a part from
 * [clipStartMs] to [clipEndMs], subtitles beside the file, chapters left out, a cover picture.
 * The phone's ffmpeg copies video as it is and encodes only sound, so it offers quick cuts but no precise ones.
 */
data class OutputSpec(
    val container: String? = null,
    val audioBitrate: Int? = null,
    val clipStartMs: Long? = null,
    val clipEndMs: Long? = null,
    val precise: Boolean = false,
    val separateSubtitles: Boolean = false,
    val dropChapters: Boolean = false,
    val coverUrl: String? = null,
) {
    /** [name] with the container's extension. */
    fun fileName(name: String): String {
        val ext = container?.lowercase() ?: return name
        val dot = name.lastIndexOf('.')
        val stem = if (dot > 0 && name.length - dot - 1 in 1..5 && ' ' !in name.substring(dot)) name.substring(0, dot) else name
        return "$stem.$ext"
    }

    companion object {
        /** Containers the phone offers, as far as its ffmpeg can make them. */
        val PHONE_CONTAINERS = listOf("MP4", "MKV", "MP3", "M4A", "OPUS", "FLAC")

        /** Containers that keep only the sound. */
        val SOUND = setOf("MP3", "M4A", "OPUS", "FLAC")

        /** Containers whose sound is always encoded again. */
        val ENCODED = setOf("MP3", "OPUS", "FLAC")

        /** A time typed as `ss`, `mm:ss` or `h:mm:ss`, in milliseconds; null if it isn't one. */
        fun parseTime(text: String): Long? {
            val parts = text.trim().replace(',', '.').takeIf { it.isNotEmpty() }?.split(':') ?: return null
            if (parts.size > 3) return null
            var seconds = 0.0
            parts.forEachIndexed { i, part ->
                val value = part.trim().toDoubleOrNull()?.takeIf { it >= 0 && it.isFinite() } ?: return null
                if ((i < parts.size - 1 && value % 1.0 != 0.0) || (i > 0 && value >= 60)) return null
                seconds = seconds * 60 + value
            }
            return Math.round(seconds * 1000)
        }

        fun formatTime(ms: Long): String {
            val s = ms / 1000
            val (h, m, sec) = Triple(s / 3600, (s % 3600) / 60, s % 60)
            return if (h > 0) "%d:%02d:%02d".format(h, m, sec) else "%d:%02d".format(m, sec)
        }
    }
}
