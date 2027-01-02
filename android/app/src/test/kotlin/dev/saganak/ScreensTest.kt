package dev.saganak

import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isEnabled
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import dev.saganak.MainActivity.Screen
import dev.saganak.core.ffi.Core
import dev.saganak.core.ffi.ImportFiles
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.ui.AddRequest
import dev.saganak.ui.FileToSend
import dev.saganak.ui.FilesToSend
import dev.saganak.ui.ImportStep
import dev.saganak.ui.PickedTorrents
import dev.saganak.ui.SettingsCategory
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private const val LIGHT = "tr-w360dp-h780dp-xhdpi"
private const val DARK = "tr-w360dp-h780dp-night-xhdpi"
private const val WIDE = "tr-w780dp-h360dp-land-xhdpi"
private const val TALL = "tr-w360dp-h1500dp-xhdpi"

/** Draws the app's own screens, on the core built for this computer, with made-up downloads. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = ScreensApp::class, shadows = [AllFiles::class], qualifiers = LIGHT)
class ScreensTest {

    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    private val controller get() = compose.activity.app.controller
    private lateinit var core: SampleCore
    private var more: DownloadItem? = null

    /** What the core read while the app was opening may come late, so the samples are put in until they stay. */
    @Before
    fun fill() {
        val field = controller.javaClass.getDeclaredField("core").apply { isAccessible = true }
        core = SampleCore(field.get(controller) as Core)
        controller.use(core)
        compose.waitUntil(30_000) {
            controller.showSamples(core)
            compose.onAllNodes(hasText(SENT_NAME, substring = true)).fetchSemanticsNodes().isNotEmpty()
        }
    }

    @Test
    fun list() = save("list")

    @Test
    @Config(qualifiers = DARK)
    fun listDark() = save("list-dark")

    @Test
    fun details() = open(Screen.Detail(ISO), "details")

    @Test
    @Config(qualifiers = TALL)
    fun detailsWhole() = open(Screen.Detail(ISO), "details-whole")

    @Test
    fun detailsTabs() {
        open(Screen.Detail(ISO), "details-status")
        tabs("details", "Kaynaklar" to "sources", "Bilgiler" to "info")
    }

    @Test
    @Config(qualifiers = WIDE)
    fun detailsWide() = open(Screen.Detail(ISO), "details-wide")

    @Test
    @Config(qualifiers = TALL, fontScale = 2f)
    fun detailsLarge() = open(Screen.Detail(ISO), "details-large")

    @Test
    @Config(qualifiers = TALL)
    fun stream() {
        open(streamItem(STREAM, DownloadStatus.DOWNLOADING), "stream")
        tabs("stream", "Akış" to "parts", "Kaynaklar" to "sources", "Bilgiler" to "info")
    }

    @Test
    fun streamReview() {
        open(streamItem(REVIEW, DownloadStatus.REVIEW), "stream-review")
        compose.waitUntil(10_000) {
            compose.onAllNodes(hasText("Eksiklerle birleştir") and isEnabled()).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("Hatalıları tekrar dene").performScrollTo().assertIsEnabled()
        compose.onNodeWithText("Eksiklerle birleştir").performScrollTo().assertIsEnabled().performClick()
        save("stream-merge")
    }

    @Test
    @Config(qualifiers = TALL)
    fun failed() = open(failedItem(), "failed")

    @Test
    @Config(qualifiers = TALL)
    fun finished() = open(finishedItem(), "finished")

    @Test
    fun received() = open(receivedItem(), "received")

    @Test
    fun sending() {
        open(Screen.Detail(-1 - SENT), "sending")
        tabs("sending", "Bilgiler" to "info")
    }

    @Test
    @Config(qualifiers = DARK)
    fun sendingDark() = open(Screen.Detail(-1 - SENT), "sending-dark")

    @Test
    fun torrent() {
        open(Screen.Detail(TORRENT), "torrent-status")
        tabs(
            "torrent", "Dosyalar" to "files", "Eşler" to "peers", "İzleyiciler" to "trackers", "Parçalar" to "pieces",
            "Paylaşım" to "sharing", "Bilgiler" to "info",
        )
    }

    @Test
    @Config(qualifiers = TALL)
    fun seeding() = open(seedingItem(), "torrent-seeding")

    @Test
    fun requests() = open(Screen.Requests(), "requests")

    @Test
    @Config(qualifiers = TALL)
    fun statistics() = open(Screen.Stats, "statistics")

    @Test
    fun update() {
        controller.offerUpdate()
        save("update-card")
        compose.activity.vm.updateOpen.value = true
        save("update-notes")
    }

    @Test
    fun add() {
        compose.activity.vm.addRequest.value = AddRequest("https://example.com/harita-verisi.zip")
        save("add")
    }

    @Test
    fun addTorrent() {
        compose.activity.vm.addRequest.value = AddRequest(torrentBytes = torrentFile())
        save("add-torrent")
    }

    @Test
    fun share() {
        compose.activity.vm.askWhereTo(
            FilesToSend(listOf(FileToSend(SENT_NAME, 3_200_000_000), FileToSend("plaj.jpg", 6_000_000)), device = "a") { null },
        )
        save("share")
    }

    @Test
    fun settings() = open(Screen.Settings, "settings")

    @Test
    @Config(qualifiers = DARK)
    fun settingsDark() = open(Screen.Settings, "settings-dark")

    @Test
    @Config(qualifiers = TALL)
    fun settingsPages() = (SettingsCategory.entries - setOf(SettingsCategory.BROWSER, SettingsCategory.LOGS)).forEach {
        open(Screen.SettingsPage(it), "settings-${it.name.lowercase().replace('_', '-')}")
        compose.activity.openScreen.value = Screen.Main
        compose.waitForIdle()
    }

    @Test
    @Config(qualifiers = TALL)
    fun importFromFlud() {
        open(Screen.Import, "import")
        val work = compose.activity.vm.importing
        compose.runOnUiThread { work.askTorrents(true) }
        save("import-flud")
        compose.onNodeWithText("İleri").assertIsNotEnabled()
        val files = ImportFiles()
        files.add("acik-kaynak-film.torrent", torrentFile())
        compose.runOnUiThread { work.picked(PickedTorrents(files, 1, 0)) }
        save("import-flud-picked")
        compose.onNodeWithText("İleri").assertIsEnabled().performClick()
        compose.waitUntil(10_000) {
            compose.waitForIdle()
            work.step == ImportStep.LIST && !work.busy
        }
        save("import-list")
        compose.onNodeWithText("Aktar").assertIsEnabled().performClick()
        compose.waitUntil(10_000) {
            compose.waitForIdle()
            work.step == ImportStep.DONE
        }
        assertEquals(1u, work.result?.torrents)
        save("import-done")
    }

    @Test
    fun importedTorrentsAreAskedAboutOnce() {
        val vm = compose.activity.vm
        more = seedingItem().copy(status = DownloadStatus.PAUSED, borrowedFrom = "Flud")
        controller.showSamples(core, more)
        compose.waitUntil(10_000) { vm.all.value.any { it.usedOutOfSight } }
        compose.runOnUiThread { vm.resume(listOf(SEEDING)) }
        save("import-release")
        compose.onNodeWithText("Bıraktı, başlat").performClick()
        compose.runOnUiThread { vm.resume(listOf(SEEDING)) }
        compose.waitForIdle()
        assertNull(vm.releaseConfirm.value)
    }

    @Test
    fun settingsOfARestoredBackupStay() {
        val vm = compose.activity.vm
        vm.updateSettings { it.copy(maxConcurrent = 7) }
        val backup = vm.exportBackup()
        vm.updateSettings { it.copy(maxConcurrent = 2) }
        vm.importBackup(backup).getOrThrow()
        vm.updateSettings { it.copy(notifyPerDownload = !it.notifyPerDownload) }
        assertEquals(7, vm.settings.value.maxConcurrent)
    }

    private fun open(screen: Screen, name: String) {
        compose.activity.openScreen.value = screen
        save(name)
    }

    private fun open(item: DownloadItem, name: String) {
        more = item
        controller.showSamples(core, more)
        open(Screen.Detail(item.id), name)
    }

    private fun tabs(page: String, vararg tabs: Pair<String, String>) = tabs.forEach { (tab, name) ->
        tap(tab)
        save("$page-$name")
    }

    private fun tap(tab: String) =
        compose.onNode(hasText(tab) and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Tab)).performScrollTo().performClick()

    private fun save(name: String) {
        controller.showSamples(core, more)
        compose.saveScreen(name)
    }
}
