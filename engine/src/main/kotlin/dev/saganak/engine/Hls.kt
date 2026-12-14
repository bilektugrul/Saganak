package dev.saganak.engine

import dev.saganak.engine.Http.await
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import java.io.IOException

sealed interface HlsPlaylist

/** [bandwidth] (bit/s) ve [resolution] ("1920x1080") listede yazıyorsa doludur. */
data class HlsTrack(
    val url: String,
    val media: HlsMedia,
    val name: String? = null,
    val language: String? = null,
    val bandwidth: Long = 0,
    val resolution: String? = null,
)

/** Dosyaya gömülecek altyazı (WebVTT ya da SRT dosyası). */
data class Subtitle(val url: String, val label: String? = null, val language: String? = null)

/**
 * Akıştan neyin indirileceği. [video]: kalite listesinin adresi, bulunamazsa [videoBandwidth] ile eşleşen kalite; ikisi de
 * yoksa en iyisi. [audio]: ses izlerinin adları; null ya da hiçbiri bulunamazsa hepsi. [subtitles]: dosyaya gömülecek altyazılar.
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
 * İndirilecek izler: görüntü (sesi içinde olabilir), varsa ayrı ses izleri ve gömülecek altyazılar.
 * [dash]: izler bir DASH tanımından geldi. [audioOptions]: seçilebilecek tüm ses izlerinin adları.
 */
data class HlsStream(
    val video: HlsTrack,
    val audio: List<HlsTrack>,
    val dash: Boolean = false,
    val subtitles: List<Subtitle> = emptyList(),
    val audioOptions: List<String> = audio.mapNotNull { it.name ?: it.language },
) {
    val tracks: List<HlsTrack> get() = listOf(video) + audio
    val needsMux: Boolean get() = audio.isNotEmpty() || subtitles.isNotEmpty()
    val extension: String get() = if (needsMux) "mp4" else video.media.extension
}

/** [names] içindeki adlarla eşleşenler; [names] null ya da hiçbiri eşleşmiyorsa hepsi. */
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
 * [extension]: parçalar birleşince oluşan dosyanın türü; fMP4 parçaları (EXT-X-MAP) MP4, MPEG-TS parçaları TS olur.
 * [mirrors]: aynı parçaları veren yansıların adres önekleri (#NP-HOSTS, #NP-FB); biri yasaklanınca diğerinden istenir.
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

/** HLS (m3u8) listeleri: ayrıştırma ve indirilecek medya listesinin seçimi. */
object Hls {

    const val MIME = "application/vnd.apple.mpegurl"
    private const val HEAD_BYTES = 2048L

    /** Liste adları çoğu zaman gizlenir (".txt", uzantısız); içerik "#EXTM3U" ile başlar. */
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

    /** Kalitenin ses grubunda kendi listesi olan ses izleri var mı? Varsa ses bu izlerden alınır. */
    private fun hasSeparateAudio(v: HlsVariant, master: HlsMaster): Boolean {
        val group = v.audioGroup ?: return false
        return master.renditions.any { it.type == "AUDIO" && it.groupId == group && it.url != null }
    }

    /**
     * Ses izleri ayrıyken kalitenin kendi içinde ses var mı? Listedeki kodek bilgisi buna kanıt değildir (kimi siteler sessiz
     * görüntüye de "mp4a" yazar); yalnızca ffmpeg yokken, sesi içinde olabilecek kaliteyi seçmek için kullanılır.
     */
    private fun needsSeparateAudio(v: HlsVariant, master: HlsMaster): Boolean {
        if (!hasSeparateAudio(v, master)) return false
        val codecs = v.codecs?.lowercase() ?: return true
        return listOf("mp4a", "ac-3", "ec-3", "opus", "mp3").none { codecs.contains(it) }
    }

    private fun chosenVariant(master: HlsMaster, choice: StreamChoice): HlsVariant? =
        choice.video?.let { u -> master.variants.firstOrNull { it.url == u } }
            ?: choice.videoBandwidth.takeIf { it > 0 }?.let { b -> master.variants.firstOrNull { it.bandwidth == b } }

    /** Ayrı ses izleri (varsayılan önce). */
    fun audioTracks(v: HlsVariant, master: HlsMaster): List<HlsRendition> {
        val group = v.audioGroup ?: return emptyList()
        return master.renditions.filter { it.type == "AUDIO" && it.groupId == group && it.url != null }
            .distinctBy { it.url }
            .sortedByDescending { it.isDefault }
    }

    /** En yüksek bant genişliğindeki, sesi kendi içinde olan kalite. */
    fun bestVariant(master: HlsMaster): HlsVariant? {
        val usable = master.variants.filterNot { needsSeparateAudio(it, master) }
        return usable.maxByOrNull { it.bandwidth }
    }

    /** Adresteki metni okur; başı [accept] koşuluna uymuyorsa (liste değilse) null döner. */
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
     * Adresteki listeyi okur; ana listeyse en iyi kaliteyi seçer. HLS değilse null döner.
     * Döndürülen adres medya listesinin adresidir (parça adresleri ona göre çözülür).
     */
    private suspend fun loadTrack(client: OkHttpClient, url: String, options: RequestOptions, name: String? = null, language: String? = null): HlsTrack {
        val media = fetchText(client, url, options)?.let { parse(it, url) } as? HlsMedia
            ?: throw DownloadError.Unknown("Kalite listesi okunamadı: $url")
        return HlsTrack(url, media, name, language)
    }

    /**
     * Adresteki akışı indirilecek izlere çevirir; HLS ya da DASH değilse null döner. Kalite, ses izleri ve altyazılar
     * [choice] ile seçilir. [canMux] açıksa ses izleri ayrı olan kalitede seçilen ses izleri eklenir ve altyazılar gömülür
     * (birleştirme için ffmpeg gerekir); kapalıysa yalnızca sesi kendi içinde olan kaliteler kullanılabilir.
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
            is HlsMedia -> HlsStream(HlsTrack(url, p), emptyList(), subtitles = subtitles)
            is HlsMaster -> {
                val picked = chosenVariant(p, choice) ?: p.variants.maxByOrNull { it.bandwidth }
                    ?: throw DownloadError.Unknown("Listede kalite yok")
                if (canMux && hasSeparateAudio(picked, p)) {
                    val all = audioTracks(picked, p)
                    val audio = all.chosen(choice.audio) { it.name }.map { loadTrack(client, it.url!!, options, it.name, it.language) }
                    HlsStream(
                        loadTrack(client, picked.url, options).copy(bandwidth = picked.bandwidth, resolution = picked.resolution), audio,
                        subtitles = subtitles, audioOptions = all.mapNotNull { it.name ?: it.language },
                    )
                } else {
                    val v = picked.takeUnless { needsSeparateAudio(it, p) } ?: bestVariant(p)
                        ?: throw DownloadError.Unknown("Ses ve görüntüsü ayrı akışlar için ffmpeg gerekli")
                    HlsStream(loadTrack(client, v.url, options).copy(bandwidth = v.bandwidth, resolution = v.resolution), emptyList(), subtitles = subtitles)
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
                    if (p.variants.isEmpty()) "Listede kalite yok" else "Ses ve görüntüsü ayrı akışlar henüz indirilemiyor"
                )
                val media = fetchText(client, v.url, options)?.let { parse(it, v.url) } as? HlsMedia
                    ?: throw DownloadError.Unknown("Kalite listesi okunamadı: ${v.url}")
                v.url to media
            }
        }
    }
}
