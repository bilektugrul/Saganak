package dev.saganak.desktop

import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.InternalComposeUiApi
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import dev.saganak.ui.MainViewModel
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

@OptIn(ExperimentalComposeUiApi::class, InternalComposeUiApi::class)
class ShortcutTest {

    private fun key(key: Key, ctrl: Boolean = false) = KeyEvent(key, KeyEventType.KeyDown, isCtrlPressed = ctrl)

    @Test fun shortcutsDriveTheMainScreen() = runBlocking {
        val root = Files.createTempDirectory("saganak-keys").toFile()
        val app = DesktopApp(File(root, "data"), File(root, "dl"))
        app.controller.enqueue(listOf(DownloadItem(url = "http://127.0.0.1:1/a.bin", fileName = "a.bin", storageKind = StorageKind.PATH, dirRef = root.path)))
        val vm = MainViewModel(app.controller, app.prefs, app.logger, app.repository, app.stats)
        val ui = DesktopPlatformUi(app)
        withTimeout(5_000) { vm.visible.first { it.isNotEmpty() } }

        assertTrue(shortcut(key(Key.N, ctrl = true), vm, ui))
        assertNotNull(vm.addRequest.value)

        assertTrue(shortcut(key(Key.A, ctrl = true), vm, ui))
        assertEquals(1, vm.selection.value.size)

        val command = async { vm.commands.first() }
        yield()
        assertTrue(shortcut(key(Key.Delete), vm, ui))
        assertEquals(MainViewModel.Command.DELETE_SELECTION, withTimeout(2_000) { command.await() })

        assertTrue(shortcut(key(Key.Escape), vm, ui))
        assertTrue(vm.selection.value.isEmpty())
        assertFalse("with nothing selected Esc is left to others", shortcut(key(Key.Escape), vm, ui))
        assertFalse("a plain letter isn't a shortcut", shortcut(key(Key.N), vm, ui))
    }
}
