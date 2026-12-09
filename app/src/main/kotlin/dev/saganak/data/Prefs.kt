package dev.saganak.data

import android.content.Context
import android.content.SharedPreferences
import androidx.core.content.edit
import dev.saganak.core.DeleteMode
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

enum class ThemeMode { SYSTEM, LIGHT, DARK, AMOLED }
enum class ListDensity { COMFORTABLE, COMPACT }
enum class ConflictPolicy { RENAME, OVERWRITE }
enum class SortOrder { DATE_DESC, DATE_ASC, NAME, SIZE, PROGRESS }

data class Settings(
    val themeMode: ThemeMode = ThemeMode.SYSTEM,
    val dynamicColor: Boolean = true,
    val accent: Int = 0,
    val density: ListDensity = ListDensity.COMFORTABLE,
    val cornerRadius: Int = 20,
    val showSegmentMap: Boolean = true,
    val speedInBits: Boolean = false,
    val maxConcurrent: Int = 3,
    val defaultConnections: Int = 8,
    val globalSpeedLimit: Long = 0,
    val wifiOnly: Boolean = false,
    val autoRetries: Int = 5,
    val restartNonResumable: Boolean = true,
    val useHttp2: Boolean = false,
    val autoResume: Boolean = true,
    val preallocate: Boolean = true,
    val storageKind: StorageKind = StorageKind.DEFAULT,
    val storageDir: String? = null,
    val hideDefaultFolder: Boolean = false,
    val categorySubfolders: Boolean = false,
    val conflictPolicy: ConflictPolicy = ConflictPolicy.RENAME,
    val clipboardDetection: Boolean = true,
    val notifyPerDownload: Boolean = true,
    val verboseLog: Boolean = false,
    val deleteMode: DeleteMode = DeleteMode.RECORD,
    val sortOrder: SortOrder = SortOrder.DATE_DESC,
)

class Prefs(context: Context) {

    private val sp: SharedPreferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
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

    /** Pano algılamasında aynı bağlantıyı tekrar önermemek için. */
    var lastClipboardUrl: String?
        get() = sp.getString("last_clip", null)
        set(value) = sp.edit { putString("last_clip", value) }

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
            wifiOnly = sp.getBoolean("wifi_only", d.wifiOnly),
            autoRetries = sp.getInt("retries", d.autoRetries),
            restartNonResumable = sp.getBoolean("restart_nonresumable", d.restartNonResumable),
            useHttp2 = sp.getBoolean("http2", d.useHttp2),
            autoResume = sp.getBoolean("auto_resume", d.autoResume),
            preallocate = sp.getBoolean("preallocate", d.preallocate),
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
        putBoolean("wifi_only", s.wifiOnly)
        putInt("retries", s.autoRetries)
        putBoolean("restart_nonresumable", s.restartNonResumable)
        putBoolean("http2", s.useHttp2)
        putBoolean("auto_resume", s.autoResume)
        putBoolean("preallocate", s.preallocate)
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
    }

    private inline fun <reified E : Enum<E>> enumOr(name: String?, fallback: E): E =
        enumValues<E>().firstOrNull { it.name == name } ?: fallback
}
