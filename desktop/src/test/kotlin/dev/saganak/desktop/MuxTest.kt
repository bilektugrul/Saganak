package dev.saganak.desktop

import com.sun.net.httpserver.HttpServer
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.StorageKind
import dev.saganak.engine.Ffmpeg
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
                ex.responseHeaders.add("Content-Type", if (file.name.endsWith(".m3u8")) "application/vnd.apple.mpegurl" else "video/mp2t")
                ex.sendResponseHeaders(200, file.length())
                ex.responseBody.use { out -> file.inputStream().use { it.copyTo(out) } }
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

    private fun run(vararg args: String): String {
        val p = ProcessBuilder(*args).redirectErrorStream(true).start()
        val out = p.inputStream.bufferedReader().readText()
        assertEquals(out, 0, p.waitFor())
        return out
    }

    @Test fun separateAudioTracksAreMergedWithFfmpeg() = runBlocking {
        val ffmpeg = Ffmpeg.find()
        assumeTrue("ffmpeg yok", ffmpeg != null)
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
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="Türkçe",LANGUAGE="tr",DEFAULT=YES,URI="tr.m3u8"
            #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",NAME="İngilizce",LANGUAGE="en",DEFAULT=NO,URI="en.m3u8"
            #EXT-X-STREAM-INF:BANDWIDTH=400000,RESOLUTION=320x240,AUDIO="a"
            v.m3u8
            """.trimIndent()
        )

        val app = DesktopApp(File(root, "data"), File(root, "dl"))
        val target = File(root, "out")
        val url = "http://127.0.0.1:${server.address.port}/master.m3u8"
        app.controller.enqueue(listOf(DownloadItem(url = url, fileName = "Dağ (240p).ts", userNamed = true, storageKind = StorageKind.PATH, dirRef = target.path)))

        val until = System.currentTimeMillis() + 60_000
        var item = app.repository.items.value.first()
        while (System.currentTimeMillis() < until && item.status != DownloadStatus.COMPLETED && item.status != DownloadStatus.FAILED) {
            Thread.sleep(100)
            item = app.repository.items.value.first()
        }
        assertEquals(item.errorMessage, DownloadStatus.COMPLETED, item.status)
        val file = File(item.fileRef!!)
        assertEquals("Dağ (240p).mp4", file.name)
        assertEquals(file.length(), item.totalBytes)
        assertEquals("yalnızca birleşmiş dosya kalmalı", listOf(file.name), target.list()!!.toList())

        val ffprobe = File(ffmpeg.parentFile, ffmpeg.name.replace("ffmpeg", "ffprobe"))
        val info = Json.parseToJsonElement(run(ffprobe.path, "-v", "error", "-show_streams", "-show_format", "-of", "json", file.path)).jsonObject
        val streams = info["streams"]!!.jsonArray.map { it.jsonObject }
        assertEquals(listOf("video", "audio", "audio"), streams.map { it["codec_type"]!!.jsonPrimitive.content })
        val languages = streams.drop(1).map { it["tags"]!!.jsonObject["language"]!!.jsonPrimitive.content }
        assertEquals(listOf("tur", "eng"), languages)
        val duration = info["format"]!!.jsonObject["duration"]!!.jsonPrimitive.content.toDouble()
        assertTrue("süre: $duration", duration in 7.5..8.6)
    }
}
