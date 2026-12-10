package dev.saganak.data

import dev.saganak.core.DeleteMode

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
    /** Bilgisayardaki tarayıcı eklentisinden yerel ağ üzerinden bağlantı alınır. */
    val receiveLinks: Boolean = false,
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
