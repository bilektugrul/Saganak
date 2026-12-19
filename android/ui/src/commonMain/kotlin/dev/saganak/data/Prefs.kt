package dev.saganak.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** Where the settings live; the Rust core keeps them. */
interface SettingsSource {
    fun load(): Settings

    /** Saves and returns the settings as stored. */
    fun save(settings: Settings): Settings
}

class Prefs(private val sp: KeyValueStore, private val source: SettingsSource) {

    private val _settings = MutableStateFlow(source.load())
    val settings: StateFlow<Settings> = _settings.asStateFlow()
    val current: Settings get() = _settings.value

    @Synchronized
    fun update(transform: (Settings) -> Settings) {
        val new = transform(_settings.value)
        if (new == _settings.value) return
        _settings.value = source.save(new)
    }

    /** Picks up changes the core made to the settings by itself, such as a renamed queue. */
    @Synchronized
    fun reload() {
        _settings.value = source.load()
    }

    /** So the same link isn't suggested again from clipboard detection. */
    var lastClipboardUrl: String?
        get() = sp.getString("last_clip", null)
        set(value) = sp.edit { putString("last_clip", value) }

    /** The pairing code the extension on the computer uses to send links; created when first asked. */
    @Synchronized
    fun linkCode(): String = sp.getString("lan_code", null) ?: renewLinkCode()

    /** When the extension in Firefox for Android last sent a request with the code; 0 when never. */
    fun extensionSeenAt(): Long = sp.getLong("extension_seen_at", 0L)

    fun noteExtensionSeen() = sp.edit { putLong("extension_seen_at", System.currentTimeMillis()) }

    @Synchronized
    fun renewLinkCode(): String = dev.saganak.core.LinkReceiver.newCode().also { code -> sp.edit { putString("lan_code", code) } }
}
