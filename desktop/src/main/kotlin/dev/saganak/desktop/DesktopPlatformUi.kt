package dev.saganak.desktop

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderSpecial
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.saganak.data.LogCategory
import dev.saganak.data.LogLevel
import javax.swing.SwingUtilities
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import dev.saganak.core.str
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.PermissionInfo
import dev.saganak.ui.PlatformUi
import dev.saganak.ui.VerifyResult
import kotlinx.coroutines.flow.MutableSharedFlow
import org.jetbrains.compose.resources.stringResource
import java.awt.Desktop
import java.awt.Toolkit
import java.awt.datatransfer.DataFlavor
import java.awt.datatransfer.StringSelection
import java.io.File
import java.util.Locale
import javax.swing.JFileChooser

class DesktopPlatformUi(private val app: DesktopApp) : PlatformUi {

    /** Messages shown briefly at the bottom of the screen. */
    val messages = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** The UI is rebuilt when the language changes. */
    var languageVersion by mutableIntStateOf(0)
        private set

    override val appVersion = APP_VERSION
    override val dynamicColorAvailable = false
    override val desktop = true
    override val languageSelectable = true
    override val hasSystemPermissions = false

    override fun currentLanguage(): String = app.store.getString(KEY_LANGUAGE, null).orEmpty()

    override fun setLanguage(tag: String) {
        app.store.edit { putString(KEY_LANGUAGE, tag.ifEmpty { null }) }
        applyLanguage(tag)
        languageVersion++
    }

    override fun open(item: DownloadItem) {
        val file = item.fileRef?.let(::File)?.takeIf { it.exists() }
        if (file == null) {
            toast(str(Res.string.toast_file_missing))
            return
        }
        desktopAction { open(file) }
    }

    /** On desktop "share" shows the file in its folder; if there's no file it copies the link. */
    override fun share(item: DownloadItem) {
        val file = item.fileRef?.let(::File)?.takeIf { it.exists() }
        if (file == null) {
            copy(item.url)
            return
        }
        desktopAction {
            if (isSupported(Desktop.Action.BROWSE_FILE_DIR)) browseFileDirectory(file) else open(file.parentFile)
        }
    }

    override fun copy(text: String) {
        Toolkit.getDefaultToolkit().systemClipboard.setContents(StringSelection(text), null)
        toast(str(Res.string.toast_copied))
    }

    override fun toast(text: String) {
        messages.tryEmit(text)
    }

    override fun browserLinkOk(): Boolean = NativeHostRegistration.isRegistered(app.dataDir)

    override fun repairBrowserLink(): Boolean = NativeHostRegistration.register(app.dataDir)

    override fun clipboardText(): String? = runCatching {
        Toolkit.getDefaultToolkit().systemClipboard.getData(DataFlavor.stringFlavor) as? String
    }.getOrNull()

    override fun shareLog(file: File) = desktopAction { open(file) }

    override fun describeLocation(kind: StorageKind, dirRef: String?): String = app.storage.describe(kind, dirRef)

    override fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String? =
        app.storage.resolveDirRef(kind, configured, hideDefault)

    @Composable
    override fun notificationPermission(tick: Int): PermissionInfo? = null

    @Composable
    override fun systemPermissions(tick: Int): List<PermissionInfo> = emptyList()

    @Composable
    override fun rememberStorageAccess(): (StorageKind, () -> Unit) -> Unit = { _, then -> then() }

    @Composable
    override fun LocationChooser(hideDefault: Boolean, onChosen: (StorageKind, String?) -> Unit, onDismiss: () -> Unit) {
        AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text(stringResource(Res.string.location_title)) },
            text = {
                Column {
                    Option(Icons.Outlined.FolderSpecial, stringResource(Res.string.location_default), app.storage.defaultDir(hideDefault).absolutePath) {
                        onChosen(StorageKind.DEFAULT, null)
                    }
                    Option(Icons.Outlined.Folder, stringResource(Res.string.location_browse), stringResource(Res.string.location_browse_desc_desktop)) {
                        pickFolder(str(Res.string.location_title))?.let { onChosen(StorageKind.PATH, it.absolutePath) }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }

    @Composable
    private fun Option(icon: ImageVector, title: String, desc: String, onClick: () -> Unit) {
        ListItem(
            headlineContent = { Text(title) },
            supportingContent = { Text(desc, maxLines = 2, overflow = TextOverflow.Ellipsis) },
            leadingContent = { Icon(icon, null) },
            colors = ListItemDefaults.colors(containerColor = Color.Transparent),
            modifier = Modifier.clip(MaterialTheme.shapes.medium).clickable(onClick = onClick),
        )
    }

    @Composable
    override fun VerifyDialog(url: String, onResult: (VerifyResult) -> Unit, onDismiss: () -> Unit) {
        val result by rememberUpdatedState(onResult)
        val linked = remember { browserLinkOk() }
        val token = remember(url) {
            BrowserVerifier.start(url) { r ->
                app.logger.log(
                    LogLevel.INFO, LogCategory.HTTP, Res.string.log_verify_result_auto, cookieNames(r.cookies),
                    detail = listOfNotNull(r.url, r.userAgent).joinToString("\n"),
                )
                SwingUtilities.invokeLater { result(r) }
            }
        }
        DisposableEffect(token) { onDispose { BrowserVerifier.cancel(token) } }
        AlertDialog(
            onDismissRequest = onDismiss,
            title = { Text(stringResource(Res.string.verify_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(stringResource(Res.string.verify_browser_hint))
                    if (!linked) Text(stringResource(Res.string.verify_browser_no_extension), color = MaterialTheme.colorScheme.error)
                }
            },
            confirmButton = { TextButton(onClick = { BrowserVerifier.open(url, token) }) { Text(stringResource(Res.string.verify_browser_reopen)) } },
            dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }

    private fun cookieNames(cookies: String): String =
        cookies.split(';').map { it.substringBefore('=').trim() }.filter { it.isNotEmpty() }.joinToString(", ").ifEmpty { "-" }

    private fun pickFolder(title: String): File? {
        val chooser = JFileChooser(app.storage.defaultDir(false).parentFile).apply {
            fileSelectionMode = JFileChooser.DIRECTORIES_ONLY
            dialogTitle = title
        }
        return if (chooser.showOpenDialog(null) == JFileChooser.APPROVE_OPTION) chooser.selectedFile else null
    }

    private fun desktopAction(block: Desktop.() -> Unit) {
        // Desktop calls can block for seconds depending on file associations; they aren't made on the UI thread.
        Thread {
            runCatching { Desktop.getDesktop().block() }.onFailure { toast(str(Res.string.toast_no_app)) }
        }.apply { isDaemon = true }.start()
    }

    companion object {
        private const val KEY_LANGUAGE = "language"
        private val systemLocale: Locale = Locale.getDefault()

        fun applyLanguage(tag: String) {
            Locale.setDefault(if (tag.isEmpty()) systemLocale else Locale.forLanguageTag(tag))
        }
    }
}
