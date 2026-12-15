package dev.saganak.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.pointer.PointerButton
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.unit.Density
import com.sun.net.httpserver.HttpServer
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.StorageKind
import dev.saganak.ui.AddRequest
import dev.saganak.ui.AddSheet
import dev.saganak.ui.LocalPlatformUi
import dev.saganak.ui.MainViewModel
import kotlinx.coroutines.runBlocking
import org.jetbrains.skia.EncodedImageFormat
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import dev.saganak.ui.SettingsCategory
import dev.saganak.ui.SettingsCategoryScreen
import dev.saganak.ui.StreamScreen
import dev.saganak.ui.StatsScreen
import dev.saganak.ui.MergeCard
import dev.saganak.core.MergeProgress
import dev.saganak.core.MergeStage
import androidx.compose.runtime.Composable
import dev.saganak.engine.HlsProgress
import dev.saganak.engine.StreamSegmentStatus
import java.io.File
import java.net.InetSocketAddress
import java.nio.file.Files
import kotlin.random.Random

class DesktopAppTest {

    private val data = Random(7).nextBytes(8 * 1024 * 1024)
    private val root = Files.createTempDirectory("saganak-desktop").toFile()
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", 0), 0).apply {
        createContext("/file.bin") { ex ->
            val range = ex.requestHeaders.getFirst("Range")?.removePrefix("bytes=")?.split('-')
            val start = range?.get(0)?.toLongOrNull() ?: 0L
            val end = range?.getOrNull(1)?.toLongOrNull() ?: (data.size - 1L)
            val length = end - start + 1
            ex.responseHeaders.add("Accept-Ranges", "bytes")
            ex.responseHeaders.add("ETag", "\"v1\"")
            ex.responseHeaders.add("Content-Type", "application/octet-stream")
            if (range != null) ex.responseHeaders.add("Content-Range", "bytes $start-$end/${data.size}")
            val code = if (range != null) 206 else 200
            if (ex.requestMethod == "HEAD") {
                ex.responseHeaders.add("Content-Length", length.toString())
                ex.sendResponseHeaders(code, -1)
                ex.close()
                return@createContext
            }
            ex.sendResponseHeaders(code, length)
            runCatching {
                ex.responseBody.use { out ->
                    var pos = start
                    while (pos <= end) {
                        val n = minOf(16 * 1024L, end - pos + 1).toInt()
                        out.write(data, pos.toInt(), n)
                        pos += n
                        Thread.sleep(20)
                    }
                }
            }
            ex.close()
        }
        createContext("/hls/") { ex ->
            val name = ex.requestURI.path.substringAfterLast('/')
            val body = if (name == "list.txt") playlist.toByteArray()
            else if (name == "master.m3u8") "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5800000,RESOLUTION=1920x1080\nlist.txt\n".toByteArray()
            else name.removePrefix("s").removeSuffix(".jpg").toInt().takeIf { it !in missing }?.let { segments.getOrNull(it) }?.let { jpeg + it }
            if (body == null) {
                ex.sendResponseHeaders(404, -1)
            } else {
                ex.responseHeaders.add("Content-Type", if (name.endsWith(".m3u8")) "application/vnd.apple.mpegurl" else if (name.endsWith(".txt")) "text/plain" else "image/jpeg")
                if (name != "list.txt") Thread.sleep(150)
                ex.sendResponseHeaders(200, body.size.toLong())
                ex.responseBody.use { it.write(body) }
            }
            ex.close()
        }
        executor = java.util.concurrent.Executors.newCachedThreadPool()
        start()
    }
    private val url = "http://127.0.0.1:${server.address.port}/file.bin"
    private val missing: MutableSet<Int> = java.util.concurrent.ConcurrentHashMap.newKeySet()

    private val jpeg = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte()) + Random(3).nextBytes(120)
    private val segments = List(40) { i ->
        ByteArray(188 * 300).also { b ->
            Random(i).nextBytes(b)
            for (p in 0 until 300) b[p * 188] = 0x47
        }
    }
    private val playlist = buildString {
        append("#EXTM3U\n#EXT-X-TARGETDURATION:4\n")
        segments.indices.forEach { append("#EXTINF:4.0,\ns$it.jpg\n") }
        append("#EXT-X-ENDLIST\n")
    }

    @After fun stop() {
        server.stop(0)
    }

    private fun waitFor(app: DesktopApp, timeoutMs: Long = 30_000, check: (DownloadItem) -> Boolean): DownloadItem {
        val until = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < until) {
            val item = app.repository.items.value.firstOrNull()
            if (item != null && check(item)) return item
            Thread.sleep(50)
        }
        error("Did not reach the expected state: ${app.repository.items.value.firstOrNull()}")
    }

    @Test fun downloadsPausesAndResumesAfterRestart() = runBlocking {
        val dataDir = File(root, "data")
        val target = File(root, "out")
        val first = DesktopApp(dataDir, File(root, "dl"))
        first.controller.enqueue(listOf(DownloadItem(url = url, fileName = "file.bin", storageKind = StorageKind.PATH, dirRef = target.path)))

        val running = waitFor(first) { (first.controller.live.value[it.id]?.downloaded ?: 0) > 1_000_000 }
        first.controller.pause(listOf(running.id))
        val paused = waitFor(first) { it.status == DownloadStatus.PAUSED }
        assertTrue("should be partly downloaded: ${paused.downloadedBytes}", paused.downloadedBytes in 1..data.size.toLong() - 1)

        val second = DesktopApp(dataDir, File(root, "dl"))
        assertEquals(paused.downloadedBytes, second.repository.items.value.single().downloadedBytes)
        second.controller.resume(listOf(paused.id))
        val done = waitFor(second) { it.status == DownloadStatus.COMPLETED }

        val file = File(done.fileRef!!)
        assertEquals(File(target, "file.bin").canonicalPath, file.canonicalPath)
        assertArrayEquals(data, file.readBytes())
    }

    @Test fun downloadsDisguisedHlsStreamAndResumes() = runBlocking {
        val dataDir = File(root, "hls-data")
        val target = File(root, "hls-out")
        val first = DesktopApp(dataDir, File(root, "dl"))
        val list = "http://127.0.0.1:${server.address.port}/hls/list.txt"
        first.controller.enqueue(listOf(DownloadItem(url = list, fileName = "Film (720p).ts", userNamed = true, connections = 4, storageKind = StorageKind.PATH, dirRef = target.path)))

        val running = waitFor(first) { (first.controller.live.value[it.id]?.downloaded ?: 0) > 200_000 }
        first.controller.pause(listOf(running.id))
        val paused = waitFor(first) { it.status == DownloadStatus.PAUSED }
        assertTrue("pausing should save progress: ${paused.segments}", paused.segments?.startsWith("hls:") == true && paused.downloadedBytes > 0)

        val second = DesktopApp(dataDir, File(root, "dl"))
        second.controller.resume(listOf(paused.id))
        val done = waitFor(second) { it.status == DownloadStatus.COMPLETED }

        val file = File(done.fileRef!!)
        assertEquals("Film (720p).ts", file.name)
        assertArrayEquals(segments.fold(ByteArray(0)) { a, b -> a + b }, file.readBytes())
        assertEquals(file.length(), done.totalBytes)
    }

    @Test fun failedStreamSegmentsWaitForReviewThenRetryAndMerge() = runBlocking {
        missing += setOf(20, 37)
        val app = DesktopApp(File(root, "review-data"), File(root, "dl"))
        val list = "http://127.0.0.1:${server.address.port}/hls/list.txt"
        app.controller.enqueue(listOf(DownloadItem(url = list, fileName = "Dizi.ts", userNamed = true, connections = 8, storageKind = StorageKind.PATH, dirRef = File(root, "review-out").path)))
        val review = waitFor(app) { it.status == DownloadStatus.REVIEW }
        val view = app.controller.streamSegments(review.id)!!.single().segments
        assertEquals(listOf(20, 37), view.filter { it.status == StreamSegmentStatus.FAILED }.map { it.index })
        assertEquals("404", view[37].error)
        assertEquals(38, view.count { it.status == StreamSegmentStatus.DONE })

        missing -= 37
        app.controller.retryStreamSegments(review.id, 0, setOf(37))
        // A one-segment attempt is so short the in-between state may be missed; once the segment's bytes are added it returns to review.
        val again = waitFor(app) { it.status == DownloadStatus.REVIEW && it.downloadedBytes > review.downloadedBytes }
        assertEquals(listOf(20), app.controller.streamSegments(again.id)!!.single().segments.filter { it.status == StreamSegmentStatus.FAILED }.map { it.index })

        render(app, "stream.png", 430, 900) { vm -> StreamScreen(vm, again.id) {} }
        render(app, "stream-wide.png", 760, 1000) { vm -> StreamScreen(vm, again.id) {} }
        app.controller.mergeStream(again.id)
        val done = waitFor(app) { it.status == DownloadStatus.COMPLETED }
        assertArrayEquals(segments.filterIndexed { i, _ -> i != 20 }.fold(ByteArray(0)) { a, b -> a + b }, File(done.fileRef!!).readBytes())
        assertEquals(listOf(20), HlsProgress.decodeAll(done.segments)!!.single().skipped)
    }

    private fun render(app: DesktopApp, name: String, width: Int, height: Int, content: @Composable (MainViewModel) -> Unit) {
        val vm = MainViewModel(app.controller, app.prefs, app.logger, app.repository, app.stats)
        val scene = ImageComposeScene(width * 2, height * 2, Density(2f)) {
            CompositionLocalProvider(LocalPlatformUi provides DesktopPlatformUi(app)) {
                SaganakTheme(app.prefs.current) { content(vm) }
            }
        }
        var image = scene.render()
        repeat(30) {
            Thread.sleep(50)
            image = scene.render((it + 1) * 100_000_000L)
        }
        val out = File(System.getProperty("saganak.renderDir") ?: root.path, name)
        out.parentFile.mkdirs()
        out.writeBytes(image.encodeToData(EncodedImageFormat.PNG)!!.bytes)
        scene.close()
    }

    @Test fun rendersMergeCard() {
        val app = DesktopApp(File(root, "merge"), File(root, "dl-merge"))
        render(app, "merge.png", 430, 360) {
            MergeCard(
                MergeProgress(
                    MergeStage.FINALIZING, MergeStage.entries, 2_100_000_000, 3_150_000_000, 410_000_000, 3, 118_000, 0, 0.0, 2, 3,
                ),
            )
        }
    }

    @Test fun rendersStats() {
        val app = DesktopApp(File(root, "stats"), File(root, "dl-stats"))
        render(app, "stats.png", 430, 700) { vm -> StatsScreen(vm) {} }
    }

    @Test fun rendersUserAgentSettings() {
        val app = DesktopApp(File(root, "ua"), File(root, "dl-ua"))
        render(app, "user-agents.png", 430, 1500) { vm -> SettingsCategoryScreen(vm, SettingsCategory.NETWORK) {} }
    }

    @Test fun rendersStreamInAddSheet() {
        val app = DesktopApp(File(root, "add-stream"), File(root, "dl-add"))
        val master = "http://127.0.0.1:${server.address.port}/hls/master.m3u8"
        render(app, "add-stream.png", 640, 900) { vm -> AddSheet(vm, AddRequest(master), dialog = true) {} }
    }

    @OptIn(ExperimentalComposeUiApi::class)
    @Test fun rendersRowContextMenu() = runBlocking {
        val app = DesktopApp(File(root, "menu"), File(root, "dl-menu"))
        app.prefs.update { it.copy(clipboardDetection = false) }
        app.controller.enqueue(listOf(DownloadItem(url = url, fileName = "file.bin", storageKind = StorageKind.PATH, dirRef = File(root, "out-menu").path)))
        waitFor(app) { it.status == DownloadStatus.COMPLETED }
        val ui = DesktopPlatformUi(app)
        val vm = MainViewModel(app.controller, app.prefs, app.logger, app.repository, app.stats)
        val scene = ImageComposeScene(1180, 760, Density(1f)) {
            CompositionLocalProvider(LocalPlatformUi provides ui) {
                SaganakTheme(app.prefs.current) { App(vm, ui) }
            }
        }
        var image = scene.render()
        repeat(10) { Thread.sleep(50); image = scene.render((it + 1) * 100_000_000L) }
        val at = Offset(200f, 190f)
        scene.sendPointerEvent(PointerEventType.Move, at)
        scene.sendPointerEvent(PointerEventType.Press, at, buttons = PointerButtons(isSecondaryPressed = true), button = PointerButton.Secondary)
        scene.sendPointerEvent(PointerEventType.Release, at, button = PointerButton.Secondary)
        repeat(10) { Thread.sleep(50); image = scene.render((it + 11) * 100_000_000L) }
        val out = File(System.getProperty("saganak.renderDir") ?: root.path, "row-menu.png")
        out.parentFile.mkdirs()
        out.writeBytes(image.encodeToData(EncodedImageFormat.PNG)!!.bytes)
        scene.close()
    }

    @Test fun rendersWindow() = runBlocking {
        val app = DesktopApp(File(root, "render"), File(root, "dl"))
        app.prefs.update { it.copy(clipboardDetection = false) }
        app.controller.enqueue(listOf(DownloadItem(url = url, fileName = "file.bin", storageKind = StorageKind.PATH, dirRef = File(root, "out2").path)))
        val item = waitFor(app) { it.status == DownloadStatus.COMPLETED }
        val ui = DesktopPlatformUi(app)
        val vm = MainViewModel(app.controller, app.prefs, app.logger, app.repository, app.stats)
        val scene = ImageComposeScene(1180, 760, Density(1f)) {
            CompositionLocalProvider(LocalPlatformUi provides ui) {
                SaganakTheme(app.prefs.current) { App(vm, ui, initialSelection = item.id) }
            }
        }
        var image = scene.render()
        repeat(20) {
            Thread.sleep(50)
            image = scene.render((it + 1) * 100_000_000L)
        }
        val out = File(System.getProperty("saganak.renderDir") ?: root.path, "desktop.png")
        out.parentFile.mkdirs()
        out.writeBytes(image.encodeToData(EncodedImageFormat.PNG)!!.bytes)
        scene.close()
    }
}
