package dev.saganak.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class Prefs(private val sp: KeyValueStore) {

    private val _settings = MutableStateFlow(read())
    val settings: StateFlow<Settings> = _settings.asStateFlow()
    val current: Settings get() = _settings.value

    @Synchronized
    fun update(transform: (Settings) -> Settings) {
        val new = transform(_settings.value)
        if (new == _settings.value) return
        write(new)
        _settings.value = new
    }

    /** So the same link isn't suggested again from clipboard detection. */
    var lastClipboardUrl: String?
        get() = sp.getString("last_clip", null)
        set(value) = sp.edit { putString("last_clip", value) }

    /** Learned request limit of a stream segment server ("connections:gapMs:longBan"), by address owner. */
    fun hostRate(host: String): String? = sp.getString("host_rate.$host", null)

    fun setHostRate(host: String, value: String) = sp.edit { putString("host_rate.$host", value) }

    /** The pairing code the extension on the computer uses to send links; created when first asked. */
    @Synchronized
    fun linkCode(): String = sp.getString("lan_code", null) ?: renewLinkCode()

    @Synchronized
    fun renewLinkCode(): String = dev.saganak.core.LinkReceiver.newCode().also { code -> sp.edit { putString("lan_code", code) } }

    /** The most connections the file server allows. */
    fun hostConnections(host: String): Int = sp.getInt("host_conns.$host", 0)

    fun setHostConnections(host: String, value: Int) = sp.edit { putInt("host_conns.$host", value) }

    /** The server serves the file only in bounded ranges. */
    fun hostBounded(host: String): Boolean = sp.getBoolean("host_bounded.$host", false)

    fun setHostBounded(host: String) = sp.edit { putBoolean("host_bounded.$host", true) }

    private fun read(): Settings {
        val d = Settings()
        return Settings(
            themeMode = enumOr(sp.getString("theme", null), d.themeMode),
            dynamicColor = sp.getBoolean("dynamic", d.dynamicColor),
            accent = sp.getInt("accent", d.accent),
            density = enumOr(sp.getString("density", null), d.density),
            cornerRadius = sp.getInt("corner", d.cornerRadius),
            showSegmentMap = sp.getBoolean("segment_map", d.showSegmentMap),
            speedInBits = sp.getBoolean("bits", d.speedInBits),
            maxConcurrent = sp.getInt("max_concurrent", d.maxConcurrent),
            defaultConnections = sp.getInt("connections", d.defaultConnections),
            globalSpeedLimit = sp.getLong("global_limit", d.globalSpeedLimit),
            avoidMetered = sp.getBoolean("avoid_metered", sp.getBoolean("wifi_only", d.avoidMetered)),
            allowedNetworks = sp.getString("networks", null)?.let(::netTypesOf)?.takeIf { it.isNotEmpty() } ?: d.allowedNetworks,
            autoRetries = sp.getInt("retries", d.autoRetries),
            restartNonResumable = sp.getBoolean("restart_nonresumable", d.restartNonResumable),
            useHttp2 = sp.getBoolean("http2", d.useHttp2),
            receiveLinks = sp.getBoolean("lan_receive", d.receiveLinks),
            autoResume = sp.getBoolean("auto_resume", d.autoResume),
            preallocate = sp.getBoolean("preallocate", d.preallocate),
            webReadyVideo = sp.getBoolean("web_ready_video", d.webReadyVideo),
            permissionsPromptSeen = sp.getBoolean("permissions_prompt_seen", d.permissionsPromptSeen),
            storageKind = enumOr(sp.getString("storage_kind", null), d.storageKind),
            storageDir = sp.getString("storage_dir", d.storageDir),
            hideDefaultFolder = sp.getBoolean("hide_default", d.hideDefaultFolder),
            categorySubfolders = sp.getBoolean("category_dirs", d.categorySubfolders),
            conflictPolicy = enumOr(sp.getString("conflict", null), d.conflictPolicy),
            clipboardDetection = sp.getBoolean("clipboard", d.clipboardDetection),
            notifyPerDownload = sp.getBoolean("notify_each", d.notifyPerDownload),
            verboseLog = sp.getBoolean("verbose_log", d.verboseLog),
            deleteMode = enumOr(sp.getString("delete_mode", null), d.deleteMode),
            sortOrder = enumOr(sp.getString("sort", null), d.sortOrder),
            userAgents = sp.getString("user_agents", null)?.let(::decodeAgents) ?: d.userAgents,
            defaultUserAgent = sp.getString("default_ua", d.defaultUserAgent),
        )
    }

    private fun write(s: Settings) = sp.edit {
        putString("theme", s.themeMode.name)
        putBoolean("dynamic", s.dynamicColor)
        putInt("accent", s.accent)
        putString("density", s.density.name)
        putInt("corner", s.cornerRadius)
        putBoolean("segment_map", s.showSegmentMap)
        putBoolean("bits", s.speedInBits)
        putInt("max_concurrent", s.maxConcurrent)
        putInt("connections", s.defaultConnections)
        putLong("global_limit", s.globalSpeedLimit)
        putBoolean("avoid_metered", s.avoidMetered)
        putString("networks", s.allowedNetworks.joinToString(",") { it.name })
        putInt("retries", s.autoRetries)
        putBoolean("restart_nonresumable", s.restartNonResumable)
        putBoolean("http2", s.useHttp2)
        putBoolean("lan_receive", s.receiveLinks)
        putBoolean("auto_resume", s.autoResume)
        putBoolean("preallocate", s.preallocate)
        putBoolean("web_ready_video", s.webReadyVideo)
        putBoolean("permissions_prompt_seen", s.permissionsPromptSeen)
        putString("storage_kind", s.storageKind.name)
        putString("storage_dir", s.storageDir)
        putBoolean("hide_default", s.hideDefaultFolder)
        putBoolean("category_dirs", s.categorySubfolders)
        putString("conflict", s.conflictPolicy.name)
        putBoolean("clipboard", s.clipboardDetection)
        putBoolean("notify_each", s.notifyPerDownload)
        putBoolean("verbose_log", s.verboseLog)
        putString("delete_mode", s.deleteMode.name)
        putString("sort", s.sortOrder.name)
        putString("user_agents", if (s.userAgents == DefaultUserAgents) null else encodeAgents(s.userAgents))
        putString("default_ua", s.defaultUserAgent)
    }

    // Identities hold no tabs or line breaks: each line is "name<TAB>identity".
    private fun encodeAgents(list: List<UserAgentPreset>) = list.joinToString("\n") { "${it.name}\t${it.value}" }

    private fun decodeAgents(text: String) = text.split('\n').filter { '\t' in it }.map {
        UserAgentPreset(it.substringBefore('\t'), it.substringAfter('\t'))
    }

    private inline fun <reified E : Enum<E>> enumOr(name: String?, fallback: E): E =
        enumValues<E>().firstOrNull { it.name == name } ?: fallback
}
