package dev.saganak.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.nio.file.Files

class PrefsTest {

    @Test fun settingsSurviveRestart() {
        val file = Files.createTempDirectory("saganak-prefs").resolve("settings.properties").toFile()
        val prefs = Prefs(PropertiesStore(file))
        assertEquals(Settings(), prefs.current)

        prefs.update { it.copy(themeMode = ThemeMode.DARK, globalSpeedLimit = 5_000_000_000, wifiOnly = true, storageDir = "C:\\İndirilenler") }
        prefs.lastClipboardUrl = "https://example.com/a?b=c"

        val reopened = Prefs(PropertiesStore(file))
        assertEquals(prefs.current, reopened.current)
        assertEquals("https://example.com/a?b=c", reopened.lastClipboardUrl)

        reopened.lastClipboardUrl = null
        assertNull(Prefs(PropertiesStore(file)).lastClipboardUrl)
    }
}
