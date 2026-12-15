package dev.saganak.engine

import dev.saganak.engine.Http.await
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import org.w3c.dom.Element
import org.xml.sax.InputSource
import java.io.IOException
import java.io.StringReader
import javax.xml.parsers.DocumentBuilderFactory
import kotlin.math.ceil

/**
 * A DASH representation. Its segments are either listed in the manifest ([segments], plus [init] if present) or the whole
 * representation is a single file ([file], SegmentBase): that file is split into ranges by its size while downloading.
 */
data class DashRepresentation(
    val id: String?,
    val bandwidth: Long,
    val width: Int,
    val height: Int,
    val mimeType: String?,
    val codecs: String?,
    val init: HlsInit?,
    val segments: List<HlsSegment>,
    val file: String? = null,
    val duration: Double = 0.0,
    val protected: Boolean = false,
)

data class DashAdaptation(
    /** "video", "audio", "text" or "image". */
    val type: String?,
    val language: String?,
    val label: String?,
    val main: Boolean,
    val representations: List<DashRepresentation>,
)

data class DashPeriod(val duration: Double?, val adaptations: List<DashAdaptation>)

data class DashManifest(val dynamic: Boolean, val duration: Double?, val periods: List<DashPeriod>)

/**
 * MPEG-DASH (mpd) manifests: parsing, and turning the tracks to download into the HLS track model. Each track becomes an
 * (f)MP4 file by joining its init segment and media segments in order, so downloading, resuming and request limits
 * follow the same path as HLS. When there are several periods, they are appended as long as they share the same init
 * segment; the first incompatible period stops it (such as ad periods in between).
 */
object Dash {

    const val MIME = "application/dash+xml"

    /** Range size that single-file representations are split into. */
    private const val CHUNK = 2L shl 20

    private val ROOT = Regex("""<([A-Za-z0-9_.-]+:)?MPD[\s>/]""")

    fun isManifest(text: String): Boolean = text.trimStart('﻿', ' ', '\t', '\r', '\n').startsWith("<") && ROOT.containsMatchIn(text)

    fun looksLikeDash(url: String, mimeType: String?): Boolean {
        val path = url.substringBefore('?').substringBefore('#').lowercase()
        return path.endsWith(".mpd") || mimeType?.lowercase().orEmpty().contains("dash+xml")
    }

    private fun resolve(base: String, ref: String): String =
        base.toHttpUrlOrNull()?.resolve(ref.trim())?.toString() ?: ref.trim()

    private fun Element.children(name: String): List<Element> {
        val out = ArrayList<Element>()
        var n = firstChild
        while (n != null) {
            if (n is Element && (n.localName ?: n.tagName.substringAfter(':')) == name) out += n
            n = n.nextSibling
        }
        return out
    }

    private fun Element.child(name: String): Element? = children(name).firstOrNull()

    private fun Element.attr(name: String): String? = getAttribute(name).takeIf { it.isNotEmpty() }

    private fun Element.base(parent: String): String =
        child("BaseURL")?.textContent?.trim()?.takeIf { it.isNotEmpty() }?.let { resolve(parent, it) } ?: parent

    private val DURATION = Regex("""^P(?:(\d+(?:\.\d+)?)Y)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)W)?(?:(\d+(?:\.\d+)?)D)?(?:T(?:(\d+(?:\.\d+)?)H)?(?:(\d+(?:\.\d+)?)M)?(?:(\d+(?:\.\d+)?)S)?)?$""")

    /** ISO 8601 duration ("PT1H2M3.5S") → seconds. */
    fun parseDuration(text: String?): Double? {
        val m = DURATION.find(text?.trim() ?: return null) ?: return null
        val units = listOf(365 * 86400.0, 30 * 86400.0, 7 * 86400.0, 86400.0, 3600.0, 60.0, 1.0)
        return units.indices.sumOf { (m.groupValues[it + 1].toDoubleOrNull() ?: 0.0) * units[it] }
    }

    private val IDENTIFIER = Regex("""\$(RepresentationID|Number|Bandwidth|Time|SubNumber)?(?:%0?(\d+)([dxX]))?\$""")

    /** Fills placeholders such as $RepresentationID$ and $Number%05d$ in a SegmentTemplate address; "$$" becomes "$". */
    fun fillTemplate(template: String, id: String?, bandwidth: Long, number: Long? = null, time: Long? = null): String =
        IDENTIFIER.replace(template) { m ->
            val value: Any? = when (m.groupValues[1]) {
                "" -> return@replace "$"
                "RepresentationID" -> return@replace id.orEmpty()
                "Number" -> number
                "Bandwidth" -> bandwidth
                "Time" -> time
                else -> null
            }
            if (value == null) return@replace m.value
            val width = m.groupValues[2]
            if (width.isEmpty()) value.toString() else "%0${width}${m.groupValues[3]}".format(value)
        }

    private fun parseRange(text: String?): LongRange? {
        val p = text?.split('-') ?: return null
        if (p.size != 2) return null
        val from = p[0].trim().toLongOrNull() ?: return null
        val to = p[1].trim().toLongOrNull() ?: return null
        return from..to
    }

    /** Merges same-named elements of the period, adaptation set and representation levels; lower ones override upper ones. */
    private class Layered(val elements: List<Element>) {
        val present get() = elements.isNotEmpty()
        fun attr(name: String): String? = elements.asReversed().firstNotNullOfOrNull { it.attr(name) }
        fun child(name: String): Element? = elements.asReversed().firstNotNullOfOrNull { it.child(name) }
    }

    fun parse(text: String, baseUrl: String): DashManifest {
        val factory = DocumentBuilderFactory.newInstance().apply {
            isNamespaceAware = true
            isExpandEntityReferences = false
            runCatching { setFeature("http://apache.org/xml/features/disallow-doctype-decl", true) }
        }
        val root = try {
            factory.newDocumentBuilder().parse(InputSource(StringReader(text.trimStart('﻿')))).documentElement
        } catch (e: Exception) {
            throw DownloadError.Unknown("Could not read the DASH manifest: ${e.message}")
        }
        val dynamic = root.attr("type") == "dynamic"
        val total = parseDuration(root.attr("mediaPresentationDuration"))
        val mpdBase = root.base(baseUrl)
        val periodElements = root.children("Period")
        val periods = periodElements.mapIndexed { i, p ->
            val start = parseDuration(p.attr("start")) ?: 0.0
            val nextStart = periodElements.getOrNull(i + 1)?.let { parseDuration(it.attr("start")) }
            val duration = parseDuration(p.attr("duration")) ?: nextStart?.let { it - start } ?: total?.let { it - start }
            parsePeriod(p, p.base(mpdBase), duration)
        }
        return DashManifest(dynamic, total, periods)
    }

    private fun parsePeriod(period: Element, base: String, duration: Double?): DashPeriod {
        val adaptations = period.children("AdaptationSet").map { set ->
            val setBase = set.base(base)
            val setProtected = set.children("ContentProtection").isNotEmpty()
            val reps = set.children("Representation").map { rep ->
                val chain = listOf(period, set, rep)
                parseRepresentation(rep, set, rep.base(setBase), chain, duration)
                    .let { if (setProtected) it.copy(protected = true) else it }
            }
            val mime = set.attr("mimeType") ?: reps.firstNotNullOfOrNull { it.mimeType }
            val codecs = set.attr("codecs") ?: reps.firstNotNullOfOrNull { it.codecs }
            DashAdaptation(
                type = set.attr("contentType") ?: mime?.substringBefore('/') ?: typeOfCodecs(codecs),
                language = set.attr("lang"),
                label = set.child("Label")?.textContent?.trim()?.takeIf { it.isNotEmpty() },
                main = set.children("Role").any { it.attr("value") == "main" },
                representations = reps,
            )
        }
        return DashPeriod(duration, adaptations)
    }

    private fun typeOfCodecs(codecs: String?): String? {
        val c = codecs?.lowercase() ?: return null
        return when {
            listOf("avc", "hvc", "hev", "vp0", "vp9", "av01", "dvh").any { c.startsWith(it) } -> "video"
            listOf("mp4a", "opus", "ac-3", "ec-3", "flac", "vorbis").any { c.startsWith(it) } -> "audio"
            else -> null
        }
    }

    private fun parseRepresentation(rep: Element, set: Element, base: String, chain: List<Element>, periodDuration: Double?): DashRepresentation {
        val id = rep.attr("id")
        val bandwidth = rep.attr("bandwidth")?.toLongOrNull() ?: 0
        val template = Layered(chain.mapNotNull { it.child("SegmentTemplate") })
        val list = Layered(chain.mapNotNull { it.child("SegmentList") })
        val segmentBase = Layered(chain.mapNotNull { it.child("SegmentBase") })
        val protected = rep.children("ContentProtection").isNotEmpty()
        val empty = DashRepresentation(
            id, bandwidth, rep.attr("width")?.toIntOrNull() ?: set.attr("width")?.toIntOrNull() ?: 0,
            rep.attr("height")?.toIntOrNull() ?: set.attr("height")?.toIntOrNull() ?: 0,
            rep.attr("mimeType") ?: set.attr("mimeType"), rep.attr("codecs") ?: set.attr("codecs"),
            init = null, segments = emptyList(), duration = periodDuration ?: 0.0, protected = protected,
        )
        return when {
            template.present -> fromTemplate(empty, template, base, periodDuration)
            list.present -> fromList(empty, list, base)
            else -> {
                val init = segmentBase.child("Initialization")
                val initUrl = init?.attr("sourceURL")?.let { resolve(base, it) }
                empty.copy(init = initUrl?.let { HlsInit(it, parseRange(init.attr("range"))) }, file = base)
            }
        }
    }

    /** SegmentTimeline: each S element has t (start), d (duration) and r (repeat; -1 means until the next S or the period end). */
    private fun timeline(timeline: Element, timescale: Long, start: Long, periodDuration: Double?): List<Pair<Long, Long>> {
        val out = ArrayList<Pair<Long, Long>>()
        val items = timeline.children("S")
        var t = start
        items.forEachIndexed { i, s ->
            t = s.attr("t")?.toLongOrNull() ?: t
            val d = s.attr("d")?.toLongOrNull()?.takeIf { it > 0 } ?: return@forEachIndexed
            val r = s.attr("r")?.toLongOrNull() ?: 0
            val count = if (r >= 0) r + 1 else {
                val end = items.getOrNull(i + 1)?.attr("t")?.toLongOrNull()
                    ?: periodDuration?.let { start + (it * timescale).toLong() }
                    ?: throw DownloadError.Unknown("Segment count is unclear in the DASH manifest")
                ceil((end - t).toDouble() / d).toLong().coerceAtLeast(0)
            }
            repeat(count.toInt()) {
                out += t to d
                t += d
            }
        }
        return out
    }

    private fun fromTemplate(rep: DashRepresentation, template: Layered, base: String, periodDuration: Double?): DashRepresentation {
        val timescale = template.attr("timescale")?.toLongOrNull()?.takeIf { it > 0 } ?: 1
        val startNumber = template.attr("startNumber")?.toLongOrNull() ?: 1
        val offset = template.attr("presentationTimeOffset")?.toLongOrNull() ?: 0
        val media = template.attr("media") ?: throw DownloadError.Unknown("The DASH manifest has no segment address")
        val initTemplate = template.attr("initialization") ?: template.child("Initialization")?.attr("sourceURL")
        val init = initTemplate?.let { HlsInit(resolve(base, fillTemplate(it, rep.id, rep.bandwidth)), null) }
        val timelineElement = template.child("SegmentTimeline")
        val times: List<Pair<Long, Long>> = if (timelineElement != null) {
            timeline(timelineElement, timescale, offset, periodDuration)
        } else {
            val d = template.attr("duration")?.toLongOrNull()?.takeIf { it > 0 }
                ?: throw DownloadError.Unknown("The DASH manifest has no segment duration")
            val end = template.attr("endNumber")?.toLongOrNull()
            val count = if (end != null) end - startNumber + 1
            else ceil((periodDuration ?: throw DownloadError.Unknown("The DASH manifest has no duration")) * timescale / d).toLong()
            List(count.coerceAtLeast(0).toInt()) { offset + it * d to d }
        }
        val segments = times.mapIndexed { i, (t, d) ->
            val number = startNumber + i
            HlsSegment(resolve(base, fillTemplate(media, rep.id, rep.bandwidth, number, t)), d.toDouble() / timescale, number, null, null)
        }
        return rep.copy(init = init, segments = segments, duration = segments.sumOf { it.duration })
    }

    private fun fromList(rep: DashRepresentation, list: Layered, base: String): DashRepresentation {
        val timescale = list.attr("timescale")?.toLongOrNull()?.takeIf { it > 0 } ?: 1
        val startNumber = list.attr("startNumber")?.toLongOrNull() ?: 1
        val d = list.attr("duration")?.toLongOrNull() ?: 0
        val times = list.child("SegmentTimeline")?.let { timeline(it, timescale, 0, null) }
        val initElement = list.child("Initialization")
        val init = initElement?.let { HlsInit(it.attr("sourceURL")?.let { u -> resolve(base, u) } ?: base, parseRange(it.attr("range"))) }
        val urls = list.elements.lastOrNull { it.children("SegmentURL").isNotEmpty() }?.children("SegmentURL").orEmpty()
        val segments = urls.mapIndexed { i, u ->
            val duration = (times?.getOrNull(i)?.second ?: d).toDouble() / timescale
            HlsSegment(u.attr("media")?.let { resolve(base, it) } ?: base, duration, startNumber + i, null, parseRange(u.attr("mediaRange")))
        }
        return rep.copy(init = init, segments = segments, duration = segments.sumOf { it.duration }.takeIf { it > 0 } ?: rep.duration)
    }

    /** The track model to download for a representation; a single-file representation is split into ranges by size. */
    private suspend fun media(client: OkHttpClient, rep: DashRepresentation, options: RequestOptions): HlsMedia {
        val extension = if (rep.mimeType.orEmpty().contains("webm")) "webm" else "mp4"
        val file = rep.file ?: return HlsMedia(rep.segments, endList = true, init = rep.init, extension = extension)
        val size = sizeOf(client, file, options)
        val segments = if (size <= 0) {
            listOf(HlsSegment(file, rep.duration, 0, null, null))
        } else {
            val count = ((size + CHUNK - 1) / CHUNK).toInt()
            List(count) { i ->
                val from = i * CHUNK
                val to = minOf(size, from + CHUNK) - 1
                HlsSegment(file, rep.duration * (to - from + 1) / size, i.toLong(), null, from..to)
            }
        }
        return HlsMedia(segments, endList = true, init = rep.init, extension = extension)
    }

    /** The file size; -1 if the server doesn't support range requests (the file is downloaded in one piece). */
    private suspend fun sizeOf(client: OkHttpClient, url: String, options: RequestOptions): Long {
        val resp = try {
            client.newCall(Http.requestBuilder(url, options).header("Range", "bytes=0-0").build()).await()
        } catch (e: IOException) {
            throw DownloadError.Network(e.message ?: e.javaClass.simpleName, e)
        }
        resp.use {
            if (Http.isChallenge(resp)) throw DownloadError.Challenge(resp.code, Http.describe(resp))
            if (!resp.isSuccessful) {
                if (resp.code == 429 || resp.code >= 500) throw DownloadError.Network(Http.describe(resp), httpCode = resp.code)
                throw DownloadError.Http(resp.code, Http.describe(resp))
            }
            if (resp.code != 206) return -1
            return Http.parseContentRange(resp.header("Content-Range"))?.third ?: -1
        }
    }

    private class Pick(val rep: DashRepresentation, val set: DashAdaptation)

    /** The best video representation of the period and the best representation of each audio set (main audio first). */
    private fun pick(period: DashPeriod): Pair<Pick?, List<Pick>> {
        val video = period.adaptations.filter { it.type == "video" }
            .flatMap { set -> set.representations.map { Pick(it, set) } }
            .maxWithOrNull(compareBy<Pick>({ it.rep.height }, { it.rep.bandwidth }))
        val audio = period.adaptations.filter { it.type == "audio" }
            .mapNotNull { set -> set.representations.maxByOrNull { it.bandwidth }?.let { Pick(it, set) } }
            .sortedByDescending { it.set.main }
        return video to audio
    }

    /**
     * Turns the manifest into tracks to download: the best video and all audio sets. Video and audio always come separately
     * in DASH, so [canMux] (ffmpeg) is needed when both exist. Live streams and DRM-protected streams can't be downloaded.
     */
    suspend fun loadStream(
        client: OkHttpClient,
        text: String,
        url: String,
        options: RequestOptions,
        canMux: Boolean,
        choice: StreamChoice = StreamChoice(),
    ): HlsStream {
        val manifest = parse(text, url)
        if (manifest.dynamic) throw DownloadError.Unknown("Live streams can't be downloaded yet")
        val periods = manifest.periods.map { pick(it) }.filter { it.first != null || it.second.isNotEmpty() }
            .map { (v, a) -> v to a.chosen(choice.audio) { it.set.label ?: it.set.language } }
        val (video, audio) = periods.firstOrNull() ?: throw DownloadError.Unknown("The DASH manifest has no video or audio")
        val audioOptions = manifest.periods.firstOrNull()?.let { pick(it).second }.orEmpty().mapNotNull { it.set.label ?: it.set.language }
        if (video == null && audio.isEmpty()) throw DownloadError.Unknown("The DASH manifest has no video or audio")
        val picks = when {
            video == null -> listOf(audio.first())
            audio.isEmpty() -> listOf(video)
            canMux -> listOf(video) + audio
            else -> throw DownloadError.Unknown("ffmpeg is needed for streams with separate audio and video")
        }
        if (picks.any { it.rep.protected }) throw DownloadError.Unknown("DRM-protected streams can't be downloaded")
        val medias = picks.map { media(client, it.rep, options) }.toMutableList()
        for ((v, a) in periods.drop(1)) {
            val tracks = if (video == null) a.take(1) else listOfNotNull(v) + if (picks.size > 1) a else emptyList()
            val matches = tracks.size == picks.size && tracks.indices.all { i ->
                val init = tracks[i].rep.init
                !tracks[i].rep.protected && tracks[i].rep.file == null && init != null && init == medias[i].init
            }
            if (!matches) break
            tracks.forEachIndexed { i, t -> medias[i] = medias[i].copy(segments = medias[i].segments + t.rep.segments) }
        }
        val all = picks.mapIndexed { i, p ->
            val r = p.rep
            HlsTrack(url, medias[i], p.set.label, p.set.language, r.bandwidth, if (r.width > 0 && r.height > 0) "${r.width}x${r.height}" else null)
        }
        return HlsStream(
            all.first(), all.drop(1), dash = true,
            subtitles = if (canMux && video != null) choice.subtitles else emptyList(),
            audioOptions = audioOptions,
            canMux = canMux && video != null,
        )
    }
}
