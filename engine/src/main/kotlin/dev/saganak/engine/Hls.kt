package dev.saganak.engine

import dev.saganak.engine.Http.await
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import java.io.IOException

sealed interface HlsPlaylist

/** [bandwidth] (bit/s) and [resolution] ("1920x1080") are set when the playlist states them. */
data class HlsTrack(
    val url: String,
    val media: HlsMedia,
    val name: String? = null,
    val language: String? = null,
    val bandwidth: Long = 0,
    val resolution: String? = null,
)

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

/**
 * Tracks to download: video (which may contain audio), separate audio tracks if any, and subtitles to embed.
 * [dash]: the tracks came from a DASH manifest. [audioOptions]: names of all selectable audio tracks.
 */
data class HlsStream(
    val video: HlsTrack,
    val audio: List<HlsTrack>,
    val dash: Boolean = false,
    val subtitles: List<Subtitle> = emptyList(),
    val audioOptions: List<String> = audio.mapNotNull { it.name ?: it.language },
    /** Subtitles the stream itself offers. */
    val subtitleOptions: List<Subtitle> = emptyList(),
    /** Whether audio tracks and subtitles can be merged in (ffmpeg is available). */
    val canMux: Boolean = false,
) {
    val tracks: List<HlsTrack> get() = listOf(video) + audio
    val needsMux: Boolean get() = audio.isNotEmpty() || subtitles.isNotEmpty()
    val extension: String get() = if (needsMux) "mp4" else video.media.extension
}

/** Those matching the names in [names]; all of them if [names] is null or nothing matches. */
internal fun <T> List<T>.chosen(names: List<String>?, name: (T) -> String?): List<T> {
    if (names == null) return this
    val wanted = filter { name(it) in names }
    return wanted.ifEmpty { this }
}

data class HlsVariant(
    val url: String,
    val bandwidth: Long,
    val resolution: String?,
    val codecs: String?,
    val audioGroup: String?,
)

data class HlsRendition(
    val type: String,
    val groupId: String?,
    val name: String?,
    val url: String?,
    val language: String? = null,
    val isDefault: Boolean = false,
)

data class HlsMaster(val variants: List<HlsVariant>, val renditions: List<HlsRendition>) : HlsPlaylist

class HlsKey(val method: String, val uri: String?, val iv: ByteArray?)

data class HlsInit(val url: String, val range: LongRange?)

data class HlsSegment(val url: String, val duration: Double, val sequence: Long, val key: HlsKey?, val range: LongRange?)

/**
 * [extension]: type of the file the segments make when joined; fMP4 segments (EXT-X-MAP) make MP4, MPEG-TS segments TS.
 * [mirrors]: address prefixes of mirrors serving the same segments (#NP-HOSTS, #NP-FB); when one is banned another is used.
 */
data class HlsMedia(
    val segments: List<HlsSegment>,
    val endList: Boolean,
    val init: HlsInit?,
    val extension: String = if (init != null) "mp4" else "ts",
    val mirrors: List<String> = emptyList(),
) : HlsPlaylist {
    val duration: Double get() = segments.sumOf { it.duration }
    val isTs: Boolean get() = extension == "ts"
}

/** HLS (m3u8) playlists: parsing and choosing the media playlist to download. */
object Hls {

    const val MIME = "application/vnd.apple.mpegurl"
    private const val HEAD_BYTES = 2048L

    /** Playlist names are often disguised (".txt", no extension); the content starts with "#EXTM3U". */
    fun isPlaylist(text: String): Boolean = text.trimStart('﻿', ' ', '\t', '\r', '\n').startsWith("#EXTM3U")

    fun looksLikeHls(url: String, mimeType: String?): Boolean {
        val path = url.substringBefore('?').substringBefore('#').lowercase()
        val mime = mimeType?.lowercase().orEmpty()
        return path.endsWith(".m3u8") || path.endsWith(".m3u") || mime.contains("mpegurl")
    }

    private val ATTR = Regex("""([A-Z0-9-]+)=("[^"]*"|[^,]*)""")

    private fun attrs(line: String): Map<String, String> =
        ATTR.findAll(line.substringAfter(':')).associate { it.groupValues[1] to it.groupValues[2].trim('"') }

    private fun resolve(base: String, ref: String): String =
        base.toHttpUrlOrNull()?.resolve(ref.trim())?.toString() ?: ref.trim()

    private fun hex(text: String): ByteArray? {
        val h = text.removePrefix("0x").removePrefix("0X")
        if (h.isEmpty() || h.length % 2 != 0) return null
        return runCatching { ByteArray(h.length / 2) { h.substring(it * 2, it * 2 + 2).toInt(16).toByte() } }.getOrNull()
            ?.let { if (it.size < 16) ByteArray(16 - it.size) + it else it }
    }

    fun parse(text: String, baseUrl: String): HlsPlaylist {
        val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
        return if (lines.any { it.startsWith("#EXT-X-STREAM-INF") }) parseMaster(lines, baseUrl) else parseMedia(lines, baseUrl)
    }

    private fun parseMaster(lines: List<String>, base: String): HlsMaster {
        val variants = ArrayList<HlsVariant>()
        val renditions = ArrayList<HlsRendition>()
        var pending: Map<String, String>? = null
        for (line in lines) {
            when {
                line.startsWith("#EXT-X-STREAM-INF") -> pending = attrs(line)
                line.startsWith("#EXT-X-MEDIA:") -> {
                    val a = attrs(line)
                    renditions += HlsRendition(
                        a["TYPE"].orEmpty(), a["GROUP-ID"], a["NAME"], a["URI"]?.let { resolve(base, it) },
                        a["LANGUAGE"], a["DEFAULT"].equals("YES", ignoreCase = true),
                    )
                }
                line.startsWith("#") -> Unit
                pending != null -> {
                    val a = pending
                    variants += HlsVariant(
                        url = resolve(base, line),
                        bandwidth = a["BANDWIDTH"]?.toLongOrNull() ?: a["AVERAGE-BANDWIDTH"]?.toLongOrNull() ?: 0,
                        resolution = a["RESOLUTION"],
                        codecs = a["CODECS"],
                        audioGroup = a["AUDIO"],
                    )
                    pending = null
                }
            }
        }
        return HlsMaster(variants, renditions)
    }

    private fun parseRange(value: String, previousEnd: Long): LongRange? {
        val length = value.substringBefore('@').toLongOrNull() ?: return null
        val offset = value.substringAfter('@', "").toLongOrNull() ?: previousEnd
        return offset until offset + length
    }

    private fun parseMedia(lines: List<String>, base: String): HlsMedia {
        val segments = ArrayList<HlsSegment>()
        var sequence = 0L
        var duration = 0.0
        var key: HlsKey? = null
        var init: HlsInit? = null
        var range: LongRange? = null
        var lastRangeEnd = 0L
        var endList = false
        val mirrors = LinkedHashSet<String>()
        for (line in lines) {
            when {
                line.startsWith("#NP-HOSTS:") || line.startsWith("#NP-FB:") ->
                    line.substringAfter(':').split('|').map { it.trim() }.filterTo(mirrors) { it.startsWith("http") }
                line.startsWith("#EXT-X-MEDIA-SEQUENCE:") -> sequence = line.substringAfter(':').trim().toLongOrNull() ?: 0
                line.startsWith("#EXTINF:") -> duration = line.substringAfter(':').substringBefore(',').trim().toDoubleOrNull() ?: 0.0
                line.startsWith("#EXT-X-KEY:") -> {
                    val a = attrs(line)
                    val method = a["METHOD"].orEmpty().uppercase()
                    key = if (method == "NONE" || method.isEmpty()) null
                    else HlsKey(method, a["URI"]?.let { resolve(base, it) }, a["IV"]?.let(::hex))
                }
                line.startsWith("#EXT-X-MAP:") -> {
                    val a = attrs(line)
                    a["URI"]?.let { uri -> init = HlsInit(resolve(base, uri), a["BYTERANGE"]?.let { parseRange(it, 0) }) }
                }
                line.startsWith("#EXT-X-BYTERANGE:") -> range = parseRange(line.substringAfter(':').trim(), lastRangeEnd)
                line.startsWith("#EXT-X-ENDLIST") -> endList = true
                line.startsWith("#") -> Unit
                else -> {
                    segments += HlsSegment(resolve(base, line), duration, sequence, key, range)
                    range?.let { lastRangeEnd = it.last + 1 }
                    sequence++
                    duration = 0.0
                    range = null
                }
            }
        }
        return HlsMedia(segments, endList, init, mirrors = if (mirrors.size > 1) mirrors.toList() else emptyList())
    }

    /** Does the quality's audio group have audio tracks with their own playlists? If so, audio is taken from those tracks. */
    private fun hasSeparateAudio(v: HlsVariant, master: HlsMaster): Boolean {
        val group = v.audioGroup ?: return false
        return master.renditions.any { it.type == "AUDIO" && it.groupId == group && it.url != null }
    }

    /**
     * When audio tracks are separate, does the quality itself contain audio? The playlist's codec list doesn't prove it (some
     * sites write "mp4a" for silent video too); it's only used to pick a quality that may contain audio when there's no ffmpeg.
     */
    private fun needsSeparateAudio(v: HlsVariant, master: HlsMaster): Boolean {
        if (!hasSeparateAudio(v, master)) return false
        val codecs = v.codecs?.lowercase() ?: return true
        return listOf("mp4a", "ac-3", "ec-3", "opus", "mp3").none { codecs.contains(it) }
    }

    private fun chosenVariant(master: HlsMaster, choice: StreamChoice): HlsVariant? =
        choice.video?.let { u -> master.variants.firstOrNull { it.url == u } }
            ?: choice.videoBandwidth.takeIf { it > 0 }?.let { b -> master.variants.firstOrNull { it.bandwidth == b } }

    /** Separate audio tracks (default first). */
    fun audioTracks(v: HlsVariant, master: HlsMaster): List<HlsRendition> {
        val group = v.audioGroup ?: return emptyList()
        return master.renditions.filter { it.type == "AUDIO" && it.groupId == group && it.url != null }
            .distinctBy { it.url }
            .sortedByDescending { it.isDefault }
    }

    /** The highest-bandwidth quality that contains its own audio. */
    fun bestVariant(master: HlsMaster): HlsVariant? {
        val usable = master.variants.filterNot { needsSeparateAudio(it, master) }
        return usable.maxByOrNull { it.bandwidth }
    }

    /** Reads the text at the address; returns null if its start doesn't satisfy [accept] (it isn't a playlist). */
    suspend fun fetchText(
        client: OkHttpClient,
        url: String,
        options: RequestOptions,
        limit: Int = 8 * 1024 * 1024,
        accept: (String) -> Boolean = ::isPlaylist,
    ): String? {
        val resp = try {
            client.newCall(Http.requestBuilder(url, options).build()).await()
        } catch (e: IOException) {
            throw DownloadError.Network(e.message ?: e.javaClass.simpleName, e)
        }
        resp.use {
            if (Http.isChallenge(resp)) throw DownloadError.Challenge(resp.code, Http.describe(resp))
            if (!resp.isSuccessful) {
                if (resp.code == 429 || resp.code >= 500) throw DownloadError.Network(Http.describe(resp), httpCode = resp.code)
                throw DownloadError.Http(resp.code, Http.describe(resp))
            }
            val source = resp.body.source()
            if (!source.request(7)) return null
            source.request(HEAD_BYTES)
            if (!accept(source.buffer.snapshot(minOf(source.buffer.size, HEAD_BYTES).toInt()).utf8())) return null
            source.request(limit.toLong())
            return source.buffer.readUtf8(minOf(source.buffer.size, limit.toLong()))
        }
    }

    /**
     * Reads the playlist at the address; if it's a master playlist, picks the best quality. Returns null if it isn't HLS.
     * The returned address is the media playlist's address (segment addresses resolve against it).
     */
    private suspend fun loadTrack(client: OkHttpClient, url: String, options: RequestOptions, name: String? = null, language: String? = null): HlsTrack {
        val media = fetchText(client, url, options)?.let { parse(it, url) } as? HlsMedia
            ?: throw DownloadError.Unknown("Could not read the quality playlist: $url")
        return HlsTrack(url, media, name, language)
    }

    /**
     * Turns the stream at the address into tracks to download; returns null if it isn't HLS or DASH. Quality, audio tracks
     * and subtitles are chosen by [choice]. With [canMux], the chosen audio tracks of a quality with separate audio are added
     * and subtitles are embedded (merging needs ffmpeg); without it only qualities that contain their own audio can be used.
     */
    suspend fun loadStream(
        client: OkHttpClient,
        url: String,
        options: RequestOptions,
        canMux: Boolean,
        choice: StreamChoice = StreamChoice(),
    ): HlsStream? {
        val text = fetchText(client, url, options) { isPlaylist(it) || Dash.isManifest(it) } ?: return null
        if (!isPlaylist(text)) return Dash.loadStream(client, text, url, options, canMux, choice)
        val subtitles = if (canMux) choice.subtitles else emptyList()
        return when (val p = parse(text, url)) {
            is HlsMedia -> HlsStream(HlsTrack(url, p), emptyList(), subtitles = subtitles, canMux = canMux)
            is HlsMaster -> {
                val picked = chosenVariant(p, choice) ?: p.variants.maxByOrNull { it.bandwidth }
                    ?: throw DownloadError.Unknown("The playlist has no qualities")
                val offered = p.renditions.filter { it.type == "SUBTITLES" && it.url != null }.distinctBy { it.url }
                    .map { Subtitle(it.url!!, it.name, it.language, it.isDefault) }
                if (canMux && hasSeparateAudio(picked, p)) {
                    val all = audioTracks(picked, p)
                    val audio = all.chosen(choice.audio) { it.name }.map { loadTrack(client, it.url!!, options, it.name, it.language) }
                    HlsStream(
                        loadTrack(client, picked.url, options).copy(bandwidth = picked.bandwidth, resolution = picked.resolution), audio,
                        subtitles = subtitles, audioOptions = all.mapNotNull { it.name ?: it.language },
                        subtitleOptions = offered, canMux = true,
                    )
                } else {
                    val v = picked.takeUnless { needsSeparateAudio(it, p) } ?: bestVariant(p)
                        ?: throw DownloadError.Unknown("ffmpeg is needed for streams with separate audio and video")
                    HlsStream(
                        loadTrack(client, v.url, options).copy(bandwidth = v.bandwidth, resolution = v.resolution), emptyList(),
                        subtitles = subtitles, subtitleOptions = offered, canMux = canMux,
                    )
                }
            }
        }
    }

    suspend fun loadMedia(client: OkHttpClient, url: String, options: RequestOptions): Pair<String, HlsMedia>? {
        val text = fetchText(client, url, options) ?: return null
        return when (val p = parse(text, url)) {
            is HlsMedia -> url to p
            is HlsMaster -> {
                val v = bestVariant(p) ?: throw DownloadError.Unknown(
                    if (p.variants.isEmpty()) "The playlist has no qualities" else "Streams with separate audio and video can't be downloaded yet"
                )
                val media = fetchText(client, v.url, options)?.let { parse(it, v.url) } as? HlsMedia
                    ?: throw DownloadError.Unknown("Could not read the quality playlist: ${v.url}")
                v.url to media
            }
        }
    }
}
