package dev.saganak

import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.performClick
import dev.saganak.core.DownloadController
import dev.saganak.core.LiveStats
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiSentOffer
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private const val LIGHT = "tr-w360dp-h780dp-xhdpi"
private const val DARK = "tr-w360dp-h780dp-night-xhdpi"
private const val SENT = "tatil-videosu.mp4"

/** Draws the app's own screens, on the core built for this computer, with made-up downloads. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = ScreensApp::class, shadows = [AllFiles::class], qualifiers = LIGHT)
class ScreensTest {

    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    @Test
    fun list() {
        fill()
        compose.saveScreen("list")
    }

    @Test
    @Config(qualifiers = DARK)
    fun listDark() {
        fill()
        compose.saveScreen("list-dark")
    }

    @Test
    fun sending() {
        openSending()
        compose.saveScreen("sending")
    }

    @Test
    @Config(qualifiers = DARK)
    fun sendingDark() {
        openSending()
        compose.saveScreen("sending-dark")
    }

    private fun openSending() {
        fill()
        compose.onAllNodes(hasText(SENT, substring = true)).onFirst().performClick()
        compose.waitForIdle()
    }

    /** The core tells what it has once the app is open, so this goes on until that is over. */
    private fun fill() {
        val controller = compose.activity.app.controller
        compose.waitUntil(30_000) {
            controller.show()
            compose.onAllNodes(hasText(SENT, substring = true)).fetchSemanticsNodes().isNotEmpty()
        }
        Thread.sleep(1000)
        controller.show()
    }

    private fun DownloadController.show() {
        val now = System.currentTimeMillis()
        set(
            "_items",
            listOf(
                item(1, "ubuntu-26.04-desktop-amd64.iso", 5_800_000_000, 2_300_000_000, DownloadStatus.DOWNLOADING, now),
                item(2, "podcast-142.mp3", 84_000_000, 84_000_000, DownloadStatus.COMPLETED, now - 60_000),
                item(3, "proje-dosyalari.zip", 640_000_000, 210_000_000, DownloadStatus.PAUSED, now - 120_000),
                item(4, "sunum.pdf", 12_000_000, 0, DownloadStatus.QUEUED, now - 180_000),
            ),
        )
        set("_live", mapOf(1L to LiveStats(2_300_000_000, 5_800_000_000, 24_000_000, 146, 8, emptyList(), List(60) { 20_000_000L + it * 70_000 })))
        val offer = FfiSentOffer(3u, 4_000_000_000uL, 1_000_000_000uL, paused = false, failed = false, held = false, pick = false, onHold = false)
        set("_sent", listOf(FfiSent(7, "a", "Masaüstü", now + 1, SENT, "ACCEPTED", 0u, null, offer)))
        set("_sending", mapOf(7L to FfiSending(7, 1_000_000_000uL, 4_000_000_000uL, 83_000_000uL, true)))
    }

    private fun item(id: Long, name: String, total: Long, done: Long, status: DownloadStatus, at: Long) = DownloadItem(
        id = id, url = "https://example.com/$name", fileName = name, totalBytes = total, downloadedBytes = done, status = status, createdAt = at,
    )

    @Suppress("UNCHECKED_CAST")
    private fun DownloadController.set(name: String, value: Any) {
        val field = DownloadController::class.java.getDeclaredField(name).apply { isAccessible = true }
        (field.get(this) as MutableStateFlow<Any>).value = value
    }
}
