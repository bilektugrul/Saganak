package dev.saganak.desktop

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.ImageComposeScene
import androidx.compose.ui.unit.Density
import com.sun.net.httpserver.HttpServer
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.StorageKind
import dev.saganak.ui.LocalPlatformUi
import dev.saganak.ui.MainViewModel
import kotlinx.coroutines.runBlocking
import org.jetbrains.skia.EncodedImageFormat
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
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
        executor = java.util.concurrent.Executors.newCachedThreadPool()
        start()
    }
    private val url = "http://127.0.0.1:${server.address.port}/file.bin"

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
        error("Beklenen duruma gelinmedi: ${app.repository.items.value.firstOrNull()}")
    }

    @Test fun downloadsPausesAndResumesAfterRestart() = runBlocking {
        val dataDir = File(root, "data")
        val target = File(root, "out")
        val first = DesktopApp(dataDir, File(root, "dl"))
        first.controller.enqueue(listOf(DownloadItem(url = url, fileName = "file.bin", storageKind = StorageKind.PATH, dirRef = target.path)))

        val running = waitFor(first) { (first.controller.live.value[it.id]?.downloaded ?: 0) > 1_000_000 }
        first.controller.pause(listOf(running.id))
        val paused = waitFor(first) { it.status == DownloadStatus.PAUSED }
        assertTrue("kısmen inmiş olmalı: ${paused.downloadedBytes}", paused.downloadedBytes in 1..data.size.toLong() - 1)

        val second = DesktopApp(dataDir, File(root, "dl"))
        assertEquals(paused.downloadedBytes, second.repository.items.value.single().downloadedBytes)
        second.controller.resume(listOf(paused.id))
        val done = waitFor(second) { it.status == DownloadStatus.COMPLETED }

        val file = File(done.fileRef!!)
        assertEquals(File(target, "file.bin").canonicalPath, file.canonicalPath)
        assertArrayEquals(data, file.readBytes())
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
