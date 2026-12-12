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

        prefs.update { it.copy(themeMode = ThemeMode.DARK, globalSpeedLimit = 5_000_000_000, avoidMetered = true, allowedNetworks = setOf(NetType.WIRED), storageDir = "C:\\İndirilenler") }
        prefs.lastClipboardUrl = "https://example.com/a?b=c"

        val reopened = Prefs(PropertiesStore(file))
        assertEquals(prefs.current, reopened.current)
        assertEquals("https://example.com/a?b=c", reopened.lastClipboardUrl)

        reopened.lastClipboardUrl = null
        assertNull(Prefs(PropertiesStore(file)).lastClipboardUrl)
    }

    @Test fun userAgentListAndDefaultSurviveRestart() {
        val file = Files.createTempDirectory("saganak-prefs").resolve("settings.properties").toFile()
        val prefs = Prefs(PropertiesStore(file))
        val mine = UserAgentPreset("Benim Firefox", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:162.0) Gecko/20100101 Firefox/162.0")
        prefs.update { it.copy(userAgents = it.userAgents.drop(1) + mine, defaultUserAgent = mine.name) }

        val reopened = Prefs(PropertiesStore(file)).current
        assertEquals(DefaultUserAgents.drop(1) + mine, reopened.userAgents)
        assertEquals(mine.value, reopened.effectiveUserAgent)
    }
}
