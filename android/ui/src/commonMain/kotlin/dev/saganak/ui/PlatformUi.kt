package dev.saganak.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.ImageBitmap
import dev.saganak.core.ffi.FfiInstalled
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.core.ffi.ImportFiles
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import kotlinx.coroutines.CoroutineScope
import org.jetbrains.compose.resources.StringResource
import java.io.File

/** Result of a bot check: the actual file address redirected to, the cookies and the browser identity. */
data class VerifyResult(val url: String?, val cookies: String, val userAgent: String)

/** A system permission shown in settings; [request] asks for it or opens the related system screen. */
class PermissionInfo(val title: StringResource, val description: StringResource, val granted: Boolean, val request: () -> Unit)

/** What came of handing an APK to the system installer; [GONE] when the file isn't there any more. */
enum class InstallStart { OPENED, GONE, FAILED }

/** The .torrent files the user showed. [left]: how many couldn't be read or were too much. */
class PickedTorrents(val files: ImportFiles, val count: Int, val left: Int)

/** What the shared screens need from the operating system. */
interface PlatformUi {
    /** The version, or the commit of a development build. */
    val appVersion: String
    val developmentBuild: Boolean
    /** The last released version. */
    val releasedVersion: String
    /** What updates are compared with. */
    val installed: FfiInstalled
    val dynamicColorAvailable: Boolean
    /** Whether to show the "Permissions" section in settings. */
    val hasSystemPermissions: Boolean

    /** Desktop with a mouse: a right click opens a context menu and doesn't stand in for a long press. */
    val desktop: Boolean get() = false

    /** The chosen language tag ("tr", "pt-BR"); empty when the system language is used. */
    fun currentLanguage(): String
    fun setLanguage(tag: String)

    fun open(item: DownloadItem)

    /** A finished picture, decoded at most [maxSide] pixels wide or high; null when it can't be shown. */
    suspend fun previewImage(item: DownloadItem, maxSide: Int): ImageBitmap? = null
    fun share(item: DownloadItem)

    /** Opens the download's folder in the system file manager. */
    fun showInFolder(item: DownloadItem)
    fun copy(text: String)
    fun toast(text: String)
    fun clipboardText(): String?
    fun shareLog(file: File)

    fun describeLocation(kind: StorageKind, dirRef: String?): String
    fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String?

    /** Permission states are re-read whenever [tick] changes (e.g. after returning from system settings). */
    @Composable
    fun notificationPermission(tick: Int): PermissionInfo?

    @Composable
    fun systemPermissions(tick: Int): List<PermissionInfo>

    /** Asks for the storage permission needed before adding; when granted or not needed, runs the second parameter right away. */
    @Composable
    fun rememberStorageAccess(): (StorageKind, () -> Unit) -> Unit

    /** A launcher for the system file picker; the picked file comes back as a reference and whether it is a document Uri. */
    @Composable
    fun rememberFilePicker(onPicked: (String, Boolean) -> Unit): () -> Unit

    /** A launcher for the system file picker that hands over what the picked file holds, or null when it is larger than [most] bytes or can't be read. */
    @Composable
    fun rememberBytesPicker(most: Int, onPicked: (ByteArray?) -> Unit): () -> Unit

    /** A launcher for the system file picker that hands over the picked file's name and what it holds, or null when it is larger than [most] bytes or can't be read. */
    @Composable
    fun rememberNamedPicker(most: Int, onPicked: (String, ByteArray?) -> Unit): () -> Unit

    /** Launchers that pick .torrent files, or a folder whose .torrent files are taken; they are read in [scope], after [onStart]. */
    @Composable
    fun rememberTorrentPickers(scope: CoroutineScope, onStart: () -> Unit, onPicked: (PickedTorrents) -> Unit): Pair<() -> Unit, () -> Unit>

    /** A launcher for the system file picker that keeps the picked files open to be sent to a device. */
    @Composable
    fun rememberSendPicker(onPicked: (List<FfiShareFile>) -> Unit): () -> Unit = {}

    /** Launchers that save `text()` to a file the user names, and read back a file the user picks. */
    @Composable
    fun rememberBackupFiles(text: () -> String, onSaved: (Boolean) -> Unit, onRead: (String) -> Unit): Pair<() -> Unit, () -> Unit>

    @Composable
    fun LocationChooser(hideDefault: Boolean, onChosen: (StorageKind, String?) -> Unit, onDismiss: () -> Unit)

    @Composable
    fun VerifyDialog(url: String, onResult: (VerifyResult) -> Unit, onDismiss: () -> Unit)

    /**
     * Takes over the system's back while [enabled]. [onProgress] follows a back gesture from 0 to 1, unless animations are
     * off; [onBack] or [onCancel] ends it.
     */
    @Composable
    fun BackGesture(enabled: Boolean, onProgress: suspend (Float) -> Unit, onCancel: suspend () -> Unit, onBack: () -> Unit)

    /** Whether links can be received from the extension on the computer over the local network. */
    val linkReceiverSupported: Boolean get() = false

    /** The "address:port" to enter in the extension; null if the receiver isn't running or there's no Wi-Fi. */
    fun linkReceiverAddress(): String? = null

    fun linkReceiverCode(): String = ""

    suspend fun renewLinkReceiverCode(): String = ""

    /** When the extension in Firefox for Android last reached the app, epoch milliseconds; 0 when never. */
    fun extensionSeenAt(): Long = 0

    /** Whether the browser extension can reach the app; null if there's no extension on this platform. */
    fun browserLinkOk(): Boolean? = null

    /** Rewrites the registration the extension needs to find the app. */
    fun repairBrowserLink(): Boolean = false

    /** A folder for downloaded app updates. */
    val updateDir: String get() = ""

    /** Whether the system lets the app install APKs. */
    fun canInstallApks(): Boolean = true

    /** Opens the system page that gives that permission; false when there is none. */
    fun openInstallAccess(): Boolean = false

    /** Hands a downloaded APK to the system installer. */
    fun installApk(path: String): InstallStart = InstallStart.FAILED

    /** Closes the app for good, stopping its background work. */
    fun quitApp() {}
}

val LocalPlatformUi = staticCompositionLocalOf<PlatformUi> { error("PlatformUi not provided") }
