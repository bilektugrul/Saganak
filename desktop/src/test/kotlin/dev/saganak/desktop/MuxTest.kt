package dev.saganak.desktop

import com.sun.net.httpserver.HttpServer
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.StorageKind
import dev.saganak.engine.Ffmpeg
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.Http
import dev.saganak.engine.Hls
import dev.saganak.engine.Mp4Faststart
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.Subtitle
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.File
import java.net.InetSocketAddress
import java.nio.file.Files

class MuxTest {

    private val root = Files.createTempDirectory("saganak-mux").toFile()
    private val media = File(root, "media").apply { mkdirs() }
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/") { ex ->
            val file = File(media, ex.requestURI.path.removePrefix("/"))
            if (!file.isFile) {
                ex.sendResponseHeaders(404, -1)
            } else {
                val type = when (file.extension) {
                    "m3u8" -> "application/vnd.apple.mpegurl"
                    "mpd" -> "application/dash+xml"
                    "ts" -> "video/mp2t"
                    else -> "video/mp4"
                }
                ex.responseHeaders.add("Content-Type", type)
                val range = ex.requestHeaders.getFirst("Range")?.let { Regex("""bytes=(\d+)-(\d+)""").find(it) }
                if (range != null) {
                    val bytes = file.readBytes()
                    val from = range.groupValues[1].toInt()
                    val to = minOf(range.groupValues[2].toInt(), bytes.size - 1)
                    ex.responseHeaders.add("Content-Range", "bytes $from-$to/${bytes.size}")
                    ex.sendResponseHeaders(206, (to - from + 1).toLong())
                    ex.responseBody.use { it.write(bytes, from, to - from + 1) }
                } else {
                    ex.sendResponseHeaders(200, file.length())
                    ex.responseBody.use { out -> file.inputStream().use { it.copyTo(out) } }
                }
            }
            ex.close()
        }
        executor = java.util.concurrent.Executors.newCachedThreadPool()
        start()
    }

    @After fun stop() {
        server.stop(0)
        root.deleteRecursively()
    }

    private fun run(vararg args: String, dir: File? = null): String {
        val p = ProcessBuilder(*args).directory(dir).redirectErrorStream(true).start()
        val out = p.inputStream.bufferedReader().readText()
        assertEquals(out, 0, p.waitFor())
        return out
    }

    @Test fun faststartRewriteKeepsTheSameFrames() {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        val input = File(root, "plain.mp4")
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=duration=3:size=320x240:rate=25",
            "-f", "lavfi", "-i", "sine=duration=3", "-c:v", "mpeg4", "-c:a", "aac", "-shortest", input.path,
        )
        val output = File(root, "fast.mp4")
        assertTrue(Mp4Faststart.rewrite(input, output))
        assertEquals("moov", String(output.readBytes().let { b -> var p = 0; while (String(b, p + 4, 4) == "ftyp") p += java.nio.ByteBuffer.wrap(b, p, 4).int; b.copyOfRange(p + 4, p + 8) }))
        fun frames(f: File) = run(ffmpeg.path, "-hide_banner", "-loglevel", "error", "-i", f.path, "-map", "0", "-f", "framemd5", "-")
        assertEquals(frames(input), frames(output))
    }

    @Test fun separateAudioTracksAreMergedWithFfmpeg() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=8",
            "-map", "0:v", "-c:v", "libx264", "-g", "25", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "v%d.ts").path, File(media, "v.m3u8").path,
            "-map", "1:a", "-c:a", "aac", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "tr%d.ts").path, File(media, "tr.m3u8").path,
            "-map", "2:a", "-c:a", "aac", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "en%d.ts").path, File(media, "en.m3u8").path,
        )
        File(media, "master.m3u8").writeText(
            """
            #EXTM3U
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Turkish",LANGUAGE="tr",DEFAULT=YES,URI="tr.m3u8"
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="English",LANGUAGE="en",DEFAULT=NO,URI="en.m3u8"
            #EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x240,AUDIO="a"
            v.m3u8
            """.trimIndent()
        )

        val file = download("master.m3u8", "Café (240p).ts")
        assertEquals("Café (240p).mp4", file.name)
        verify(ffmpeg, file, listOf("tur", "eng"))
    }

    /** As on the site: the video playlist says "mp4a" but is silent; the chosen dub and subtitles go into one MP4 file. */
    @Test fun chosenDubAndSubtitlesAreEmbedded() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=8",
            "-map", "0:v", "-c:v", "libx264", "-g", "25", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "v%d.ts").path, File(media, "v.m3u8").path,
            "-map", "1:a", "-c:a", "aac", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "tr%d.ts").path, File(media, "tr.m3u8").path,
            "-map", "2:a", "-c:a", "aac", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "en%d.ts").path, File(media, "en.m3u8").path,
        )
        File(media, "dual.m3u8").writeText(
            """
            #EXTM3U
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="g",NAME="Turkish",DEFAULT=YES,URI="tr.m3u8"
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="g",NAME="Original Audio",DEFAULT=NO,URI="en.m3u8"
            #EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x240,CODECS="avc1.640028,mp4a.40.2",AUDIO="g"
            v.m3u8
            """.trimIndent()
        )
        File(media, "tr.vtt").writeText("WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nMerhaba\n")
        File(media, "en.vtt").writeText("WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nHello\n")
        val base = "http://127.0.0.1:${server.address.port}"
        val choice = StreamChoice(
            audio = listOf("Original Audio"),
            subtitles = listOf(Subtitle("$base/tr.vtt", "Turkish", "tr"), Subtitle("$base/en.vtt", "English", "en"), Subtitle("$base/gone.vtt", "Gone")),
        )
        val file = download("dual.m3u8", "Film.ts", choice)
        assertEquals("Film.mp4", file.name)
        val ffprobe = File(ffmpeg.parentFile, ffmpeg.name.replace("ffmpeg", "ffprobe"))
        val info = Json.parseToJsonElement(run(ffprobe.path, "-v", "error", "-show_streams", "-of", "json", file.path)).jsonObject
        val streams = info["streams"]!!.jsonArray.map { it.jsonObject }
        assertEquals(listOf("video", "audio", "subtitle", "subtitle"), streams.map { it["codec_type"]!!.jsonPrimitive.content })
        fun tag(i: Int, key: String) = streams[i]["tags"]?.jsonObject?.get(key)?.jsonPrimitive?.content
        assertEquals("Original Audio", tag(1, "handler_name"))
        assertEquals("English", tag(3, "handler_name"))
        assertEquals(listOf("tur", "eng"), listOf(tag(2, "language"), tag(3, "language")))
        assertEquals("mov_text", streams[2]["codec_name"]!!.jsonPrimitive.content)
    }

    /** Subtitles offered by the master playlist itself, as playlists of WebVTT segments, are joined and embedded. */
    @Test fun subtitlePlaylistsFromTheMasterAreEmbedded() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
            "-map", "0:v", "-c:v", "libx264", "-g", "25", "-f", "hls", "-hls_time", "2", "-hls_playlist_type", "vod",
            "-hls_segment_filename", File(media, "sv%d.ts").path, File(media, "sv.m3u8").path,
        )
        File(media, "s0.vtt").writeText("WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:0,LOCAL:00:00:00.000\n\n00:00:01.000 --> 00:00:03.000\nMerhaba\n")
        File(media, "s1.vtt").writeText("WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:0,LOCAL:00:00:00.000\n\n00:00:05.000 --> 00:00:07.000\nDunya\n")
        File(media, "subs.m3u8").writeText("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\ns0.vtt\n#EXTINF:4,\ns1.vtt\n#EXT-X-ENDLIST\n")
        File(media, "withsubs.m3u8").writeText(
            """
            #EXTM3U
            #EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",NAME="Türkçe",LANGUAGE="tr",DEFAULT=YES,URI="subs.m3u8"
            #EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x240,CODECS="avc1.640028",SUBTITLES="s"
            sv.m3u8
            """.trimIndent()
        )
        val base = "http://127.0.0.1:${server.address.port}"
        val offered = Hls.loadStream(Http.newClient(), "$base/withsubs.m3u8", RequestOptions(), canMux = true)!!.subtitleOptions
        assertEquals(listOf(Subtitle("$base/subs.m3u8", "Türkçe", "tr", isDefault = true)), offered)
        val file = download("withsubs.m3u8", "Dizi.ts", StreamChoice(subtitles = offered))
        val srt = run(ffmpeg.path, "-hide_banner", "-loglevel", "error", "-i", file.path, "-map", "0:s", "-f", "srt", "-")
        assertTrue(srt, srt.contains("Merhaba") && srt.contains("Dunya") && srt.contains("00:00:05,000"))
    }

    @Test fun dashTemplateTracksAreMergedWithFfmpeg() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=8",
            "-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "libx264", "-g", "25", "-c:a", "aac",
            "-metadata:s:a:0", "language=tur", "-metadata:s:a:1", "language=eng",
            "-f", "dash", "-seg_duration", "2", "-use_template", "1", "-use_timeline", "1",
            "-adaptation_sets", "id=0,streams=v id=1,streams=1 id=2,streams=2", "manifest.mpd", dir = media,
        )
        val file = download("manifest.mpd", "manifest.mpd")
        assertEquals("manifest.mp4", file.name)
        verify(ffmpeg, file, listOf("tur", "eng"))
    }

    /** Video defined with SegmentList byte ranges, audio as a single file with SegmentBase. */
    @Test fun dashSingleFileTracksAreMergedWithFfmpeg() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg not found", ffmpeg != null)
        val mpd = File(media, "single.mpd")
        run(
            ffmpeg!!.path, "-hide_banner", "-loglevel", "error",
            "-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=8",
            "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-g", "25", "-c:a", "aac",
            "-f", "dash", "-single_file", "1", "-seg_duration", "2",
            "-adaptation_sets", "id=0,streams=v id=1,streams=a", mpd.name, dir = media,
        )
        val audioList = Regex("""single-stream1\.mp4</BaseURL>\s*<SegmentList.*?</SegmentList>""", RegexOption.DOT_MATCHES_ALL)
        val text = mpd.readText()
        assertTrue(text, audioList.containsMatchIn(text))
        mpd.writeText(audioList.replace(text) { it.value.substringBefore("<SegmentList") + "<SegmentBase/>" })
        val file = download("single.mpd", "Tek.mpd")
        assertEquals("Tek.mp4", file.name)
        verify(ffmpeg, file, emptyList())
    }

    private suspend fun download(path: String, name: String, stream: StreamChoice? = null): File {
        val app = DesktopApp(File(root, "data"), File(root, "dl"))
        val target = File(root, "out")
        val url = "http://127.0.0.1:${server.address.port}/$path"
        app.controller.enqueue(listOf(DownloadItem(url = url, fileName = name, userNamed = true, storageKind = StorageKind.PATH, dirRef = target.path, stream = stream)))

        val until = System.currentTimeMillis() + 60_000
        var item = app.repository.items.value.first()
        while (System.currentTimeMillis() < until && item.status != DownloadStatus.COMPLETED && item.status != DownloadStatus.FAILED) {
            Thread.sleep(100)
            item = app.repository.items.value.first()
        }
        assertEquals(item.errorMessage, DownloadStatus.COMPLETED, item.status)
        val file = File(item.fileRef!!)
        assertEquals(file.length(), item.totalBytes)
        assertEquals("only the merged file should remain", listOf(file.name), target.list()!!.toList())
        return file
    }

    /** A video and audio tracks in [languages] (one without a language tag if empty), about 8 seconds. */
    private fun verify(ffmpeg: File, file: File, languages: List<String>) {
        val ffprobe = File(ffmpeg.parentFile, ffmpeg.name.replace("ffmpeg", "ffprobe"))
        val info = Json.parseToJsonElement(run(ffprobe.path, "-v", "error", "-show_streams", "-show_format", "-of", "json", file.path)).jsonObject
        val streams = info["streams"]!!.jsonArray.map { it.jsonObject }
        val audioCount = languages.size.coerceAtLeast(1)
        assertEquals(listOf("video") + List(audioCount) { "audio" }, streams.map { it["codec_type"]!!.jsonPrimitive.content })
        if (languages.isNotEmpty()) {
            assertEquals(languages, streams.drop(1).map { it["tags"]!!.jsonObject["language"]!!.jsonPrimitive.content })
        }
        val duration = info["format"]!!.jsonObject["duration"]!!.jsonPrimitive.content.toDouble()
        assertTrue("duration: $duration", duration in 7.5..8.6)
    }
}
