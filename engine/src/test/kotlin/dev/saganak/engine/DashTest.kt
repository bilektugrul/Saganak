package dev.saganak.engine

import com.sun.net.httpserver.HttpServer
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetSocketAddress
import kotlin.random.Random

class DashTest {

    private val client = Http.newClient(readTimeoutSec = 10)
    private val random = Random(7)
    private val files = HashMap<String, ByteArray>()
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/") { ex ->
            val body = files[ex.requestURI.path]
            if (body == null) {
                ex.sendResponseHeaders(404, -1)
            } else {
                ex.responseHeaders.add("Content-Type", if (ex.requestURI.path.endsWith(".mpd")) Dash.MIME else "video/mp4")
                val range = ex.requestHeaders.getFirst("Range")?.let { Regex("""bytes=(\d+)-(\d+)""").find(it) }
                if (range != null) {
                    val from = range.groupValues[1].toInt()
                    val to = minOf(range.groupValues[2].toInt(), body.size - 1)
                    ex.responseHeaders.add("Content-Range", "bytes $from-$to/${body.size}")
                    ex.sendResponseHeaders(206, (to - from + 1).toLong())
                    ex.responseBody.use { it.write(body, from, to - from + 1) }
                } else {
                    ex.sendResponseHeaders(200, body.size.toLong())
                    ex.responseBody.use { it.write(body) }
                }
            }
            ex.close()
        }
        executor = java.util.concurrent.Executors.newCachedThreadPool()
        start()
    }
    private val base = "http://127.0.0.1:${server.address.port}"

    @After fun stop() = server.stop(0)

    private fun mpd(body: String, extra: String = "") = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!-- örnek -->
        <MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT9.5S" $extra>
        $body
        </MPD>
    """.trimIndent()

    @Test fun detectsManifests() {
        assertTrue(Dash.isManifest(mpd("<Period/>")))
        assertTrue(Dash.isManifest("<dash:MPD xmlns:dash=\"urn:mpeg:dash:schema:mpd:2011\"/>"))
        assertTrue(!Dash.isManifest("#EXTM3U\n"))
        assertTrue(Dash.looksLikeDash("https://a.example/v/manifest.mpd?token=1", null))
        assertTrue(Dash.looksLikeDash("https://a.example/v/manifest", "application/dash+xml; charset=utf-8"))
        assertEquals(3723.5, Dash.parseDuration("PT1H2M3.5S")!!, 0.001)
        assertEquals("v-1-128000-00042-9000.m4s", Dash.fillTemplate("\$RepresentationID\$-\$Bandwidth\$-\$Number%05d\$-\$Time\$.m4s", "v-1", 128000, 42, 9000))
        assertEquals("a\$b", Dash.fillTemplate("a\$\$b", null, 0))
    }

    @Test fun parsesNumberTemplateWithBaseUrls() {
        val m = Dash.parse(
            mpd(
                """
                <BaseURL>https://cdn.example/root/</BaseURL>
                <Period>
                  <BaseURL>p1/</BaseURL>
                  <AdaptationSet mimeType="video/mp4">
                    <BaseURL>video/</BaseURL>
                    <SegmentTemplate timescale="1000" duration="4000" startNumber="5" initialization="${'$'}RepresentationID${'$'}/init.mp4" media="${'$'}RepresentationID${'$'}/${'$'}Number%03d${'$'}.m4s"/>
                    <Representation id="low" bandwidth="500000" width="640" height="360"/>
                    <Representation id="hd" bandwidth="3000000" width="1920" height="1080"><BaseURL>/abs/</BaseURL></Representation>
                  </AdaptationSet>
                </Period>
                """
            ),
            "https://origin.example/x/manifest.mpd",
        )
        val reps = m.periods.single().adaptations.single().representations
        val low = reps[0]
        assertEquals("https://cdn.example/root/p1/video/low/init.mp4", low.init!!.url)
        assertEquals(3, low.segments.size)
        assertEquals("https://cdn.example/root/p1/video/low/005.m4s", low.segments[0].url)
        assertEquals("https://cdn.example/root/p1/video/low/007.m4s", low.segments[2].url)
        assertEquals(4.0, low.segments[0].duration, 0.001)
        assertEquals("https://cdn.example/abs/hd/006.m4s", reps[1].segments[1].url)
        assertEquals(1080, reps[1].height)
    }

    @Test fun parsesTimelineWithRepeats() {
        val m = Dash.parse(
            mpd(
                """
                <Period duration="PT15S">
                  <AdaptationSet contentType="audio" lang="tr">
                    <SegmentTemplate timescale="10" presentationTimeOffset="100" media="a/${'$'}Time${'$'}.m4s" initialization="a/init.mp4">
                      <SegmentTimeline><S t="100" d="20" r="1"/><S d="30"/><S t="200" d="25" r="-1"/></SegmentTimeline>
                    </SegmentTemplate>
                    <Representation id="a" bandwidth="128000" codecs="mp4a.40.2"/>
                  </AdaptationSet>
                </Period>
                """
            ),
            "https://cdn.example/m.mpd",
        )
        val set = m.periods.single().adaptations.single()
        assertEquals("audio", set.type)
        assertEquals("tr", set.language)
        val urls = set.representations.single().segments.map { it.url.substringAfterLast('/') }
        assertEquals(listOf("100.m4s", "120.m4s", "140.m4s", "200.m4s", "225.m4s"), urls)
    }

    @Test fun parsesSegmentListAndSegmentBase() {
        val m = Dash.parse(
            mpd(
                """
                <Period>
                  <AdaptationSet mimeType="video/mp4">
                    <Representation id="v" bandwidth="1000">
                      <BaseURL>v.mp4</BaseURL>
                      <SegmentList timescale="1" duration="2">
                        <Initialization range="0-99"/>
                        <SegmentURL mediaRange="100-199"/>
                        <SegmentURL media="other.m4s"/>
                      </SegmentList>
                    </Representation>
                  </AdaptationSet>
                  <AdaptationSet mimeType="audio/mp4">
                    <Representation id="a" bandwidth="1000"><BaseURL>sound/a.m4a</BaseURL><SegmentBase indexRange="700-800"/></Representation>
                  </AdaptationSet>
                </Period>
                """
            ),
            "https://cdn.example/dir/m.mpd",
        )
        val (video, audio) = m.periods.single().adaptations
        val v = video.representations.single()
        assertEquals(HlsInit("https://cdn.example/dir/v.mp4", 0L..99L), v.init)
        assertEquals(100L..199L, v.segments[0].range)
        assertEquals("https://cdn.example/dir/v.mp4", v.segments[0].url)
        assertEquals("https://cdn.example/dir/other.m4s", v.segments[1].url)
        assertNull(v.segments[1].range)
        val a = audio.representations.single()
        assertEquals("https://cdn.example/dir/sound/a.m4a", a.file)
        assertEquals(9.5, a.duration, 0.001)
    }

    @Test fun rejectsLiveAndProtectedStreams(): Unit = runBlocking {
        val live = mpd("<Period/>").replace("type=\"static\"", "type=\"dynamic\"")
        val liveError = runCatching { Dash.loadStream(client, live, "$base/l.mpd", RequestOptions(), true) }.exceptionOrNull()
        assertTrue(liveError?.message.orEmpty(), liveError?.message.orEmpty().contains("Canlı"))
        val drm = mpd(
            """
            <Period><AdaptationSet mimeType="video/mp4">
              <ContentProtection schemeIdUri="urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed"/>
              <SegmentTemplate duration="2" media="${'$'}Number${'$'}.m4s"/>
              <Representation id="v" bandwidth="1"/>
            </AdaptationSet></Period>
            """
        )
        val drmError = runCatching { Dash.loadStream(client, drm, "$base/d.mpd", RequestOptions(), true) }.exceptionOrNull()
        assertTrue(drmError?.message.orEmpty(), drmError?.message.orEmpty().contains("DRM"))
    }

    @Test fun downloadsTemplateTracksAndChunkedSingleFile(): Unit = runBlocking {
        val videoInit = random.nextBytes(300)
        val videoSegs = List(5) { random.nextBytes(1000 + it) }
        files["/v/hd/init.mp4"] = videoInit
        videoSegs.forEachIndexed { i, s -> files["/v/hd/${i + 1}.m4s"] = s }
        files["/v/sd/init.mp4"] = ByteArray(10)
        val whole = random.nextBytes((5L shl 20).toInt() + 123)
        files["/a/en.mp4"] = whole
        files["/stream.mpd"] = mpd(
            """
            <Period>
              <AdaptationSet contentType="video">
                <SegmentTemplate timescale="1" duration="2" initialization="v/${'$'}RepresentationID${'$'}/init.mp4" media="v/${'$'}RepresentationID${'$'}/${'$'}Number${'$'}.m4s"/>
                <Representation id="sd" bandwidth="100" height="360"/>
                <Representation id="hd" bandwidth="900" height="720"/>
              </AdaptationSet>
              <AdaptationSet contentType="audio" lang="en"><Label>English</Label>
                <Representation id="en" bandwidth="128000"><BaseURL>a/en.mp4</BaseURL><SegmentBase/></Representation>
              </AdaptationSet>
              <AdaptationSet contentType="audio" lang="tr"><Role schemeIdUri="urn:mpeg:dash:role:2011" value="main"/>
                <SegmentTemplate timescale="1" duration="5" initialization="a/tr-init.mp4" media="a/tr-${'$'}Number${'$'}.m4s"/>
                <Representation id="tr" bandwidth="96000"/>
              </AdaptationSet>
            </Period>
            """
        ).toByteArray()
        val trInit = random.nextBytes(50)
        val trSegs = List(2) { random.nextBytes(400) }
        files["/a/tr-init.mp4"] = trInit
        trSegs.forEachIndexed { i, s -> files["/a/tr-${i + 1}.m4s"] = s }

        val stream = Hls.loadStream(client, "$base/stream.mpd", RequestOptions(), canMux = true)!!
        assertTrue(stream.dash)
        assertTrue(stream.needsMux)
        assertEquals("mp4", stream.extension)
        assertEquals(listOf("tr", "en"), stream.audio.map { it.language })
        assertEquals("English", stream.audio[1].name)
        assertEquals(3, stream.audio[1].media.segments.size)

        val expected = listOf(
            videoSegs.fold(videoInit) { a, b -> a + b },
            trSegs.fold(trInit) { a, b -> a + b },
            whole,
        )
        stream.tracks.forEachIndexed { i, track ->
            val sink = MemorySink(0)
            HlsDownloader(client, track.media, RequestOptions(), 3, sink).run()
            assertArrayEquals("iz $i", expected[i], sink.bytes)
        }

        val error = runCatching { Hls.loadStream(client, "$base/stream.mpd", RequestOptions(), canMux = false) }.exceptionOrNull()
        assertTrue(error?.message.orEmpty().contains("ffmpeg"))
    }

    @Test fun resumesDashTrack(): Unit = runBlocking {
        val init = random.nextBytes(100)
        val segs = List(4) { random.nextBytes(500) }
        files["/r/init.mp4"] = init
        segs.forEachIndexed { i, s -> files["/r/${i + 1}.m4s"] = s }
        files["/r.mpd"] = mpd(
            """<Period><AdaptationSet mimeType="audio/mp4"><SegmentTemplate duration="2" initialization="r/init.mp4" media="r/${'$'}Number${'$'}.m4s"/><Representation id="a" bandwidth="1"/></AdaptationSet></Period>""",
        ).replace("PT9.5S", "PT8S").toByteArray()
        val stream = Hls.loadStream(client, "$base/r.mpd", RequestOptions(), canMux = false)!!
        assertTrue(!stream.needsMux)
        val done = init + segs[0]
        val sink = MemorySink(0).apply { bytes = done + ByteArray(77) }
        HlsDownloader(client, stream.video.media, RequestOptions(), 2, sink, resume = HlsProgress(1, done.size.toLong())).run()
        assertArrayEquals(segs.fold(init) { a, b -> a + b }, sink.bytes)
    }

    @Test fun joinsPeriodsSharingInitialization() {
        val period = """<Period duration="PT4S"><AdaptationSet mimeType="video/mp4"><SegmentTemplate duration="2" startNumber="%d" initialization="init.mp4" media="${'$'}Number${'$'}.m4s"/><Representation id="v" bandwidth="1"/></AdaptationSet></Period>"""
        val text = mpd(period.format(1) + period.format(3)).replace("PT9.5S", "PT8S")
        val stream = runBlocking { Dash.loadStream(client, text, "$base/p.mpd", RequestOptions(), true) }
        assertEquals((1..4).map { "$base/$it.m4s" }, stream.video.media.segments.map { it.url })
    }
}
