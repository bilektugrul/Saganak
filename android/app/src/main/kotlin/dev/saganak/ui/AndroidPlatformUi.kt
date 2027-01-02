package dev.saganak.ui

import android.graphics.ImageDecoder
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import android.Manifest
import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.PredictiveBackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import dev.saganak.AppLanguage
import dev.saganak.BuildConfig
import dev.saganak.core.AlarmScheduler
import dev.saganak.app
import dev.saganak.core.Logger
import dev.saganak.core.ffi.FfiInstalled
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.core.ffi.ImportFiles
import dev.saganak.core.localAddress
import dev.saganak.core.str
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.storage.StorageManager
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream

private const val MAX_TORRENT_BYTES = 32 * 1024 * 1024
/** Torrent files taken for one import at most. */
private const val MAX_TORRENTS = 5_000
private const val MAX_TORRENTS_BYTES = 256 * 1024 * 1024

class AndroidPlatformUi(
    private val activity: ComponentActivity,
    private val storage: StorageManager,
    private val scheduler: AlarmScheduler,
    private val logger: Logger,
) : PlatformUi {

    override val developmentBuild: Boolean = BuildConfig.COMMIT.isNotEmpty()
    override val appVersion: String = BuildConfig.COMMIT.ifEmpty { BuildConfig.RELEASED_VERSION }
    override val releasedVersion: String = BuildConfig.RELEASED_VERSION
    override val installed = FfiInstalled(
        version = BuildConfig.RELEASED_VERSION,
        build = BuildConfig.BUILD.takeIf { it > 0 }?.toUInt(),
        reference = BuildConfig.COMMIT.removeSuffix("-dirty").takeIf { it.isNotEmpty() && it != "unknown" } ?: "v${BuildConfig.RELEASED_VERSION}",
    )

    override val updateDir: String
        get() = java.io.File(activity.cacheDir, "updates").apply { mkdirs() }.path

    override fun canInstallApks(): Boolean = activity.packageManager.canRequestPackageInstalls()

    override fun openInstallAccess(): Boolean =
        try {
            activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
            true
        } catch (e: ActivityNotFoundException) {
            false
        }

    override fun installApk(path: String): InstallStart {
        val file = File(path)
        if (!file.exists()) return InstallStart.GONE
        val uri = FileProvider.getUriForFile(activity, "${BuildConfig.APPLICATION_ID}.files", file)
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, "application/vnd.android.package-archive")
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        return try {
            activity.startActivity(intent)
            InstallStart.OPENED
        } catch (e: ActivityNotFoundException) {
            InstallStart.FAILED
        } catch (e: SecurityException) {
            InstallStart.FAILED
        }
    }

    override fun quitApp() {
        activity.stopService(android.content.Intent(activity, dev.saganak.service.DownloadService::class.java))
        activity.finishAndRemoveTask()
    }
    override val dynamicColorAvailable = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
    override val hasSystemPermissions = true
    override val linkReceiverSupported = true

    override fun linkReceiverAddress(): String? {
        val port = activity.app.controller.receiverPort() ?: return null
        return localAddress()?.let { "$it:$port" }
    }

    override fun linkReceiverCode(): String = activity.app.controller.receiverCode()

    override fun extensionSeenAt(): Long = activity.app.controller.extensionSeenAt()

    override suspend fun renewLinkReceiverCode(): String = activity.app.controller.renewReceiverCode()

    override fun currentLanguage(): String = AppLanguage.chosen(activity)

    override fun setLanguage(tag: String) {
        if (!AppLanguage.choose(activity, tag)) return
        activity.app.followLanguage()
        activity.recreate()
    }

    override suspend fun previewImage(item: DownloadItem, maxSide: Int): ImageBitmap? = withContext(Dispatchers.IO) {
        val uri = storage.contentUri(item) ?: return@withContext null
        try {
            val source = ImageDecoder.createSource(activity.contentResolver, uri)
            ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
                val side = maxOf(info.size.width, info.size.height)
                if (side > maxSide) decoder.setTargetSampleSize((side + maxSide - 1) / maxSide)
            }.asImageBitmap()
        } catch (e: Exception) {
            null
        }
    }

    override fun open(item: DownloadItem) {
        val uri = storage.contentUri(item)
        if (uri == null) {
            toast(str(Res.string.toast_file_missing))
            return
        }
        val type = item.mimeType?.substringBefore(';') ?: activity.contentResolver.getType(uri) ?: "*/*"
        val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            activity.startActivity(Intent.createChooser(intent, item.fileName))
        } catch (e: ActivityNotFoundException) {
            toast(str(Res.string.toast_no_app))
        }
    }

    override fun share(item: DownloadItem) {
        val uri = storage.contentUri(item)
        val intent = Intent(Intent.ACTION_SEND)
        if (uri != null) {
            intent.setType(item.mimeType?.substringBefore(';') ?: "*/*")
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } else {
            intent.setType("text/plain").putExtra(Intent.EXTRA_TEXT, item.url)
        }
        activity.startActivity(Intent.createChooser(intent, item.fileName))
    }

    override fun showInFolder(item: DownloadItem) {
        val uri = storage.folderUri(item) ?: return open(item)
        val intent = Intent(Intent.ACTION_VIEW)
            .setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            activity.startActivity(intent)
        } catch (e: ActivityNotFoundException) {
            open(item)
        }
    }

    override fun copy(text: String) {
        activity.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("url", text))
        toast(str(Res.string.toast_copied))
    }

    override fun toast(text: String) {
        Toast.makeText(activity, text, Toast.LENGTH_SHORT).show()
    }

    override fun clipboardText(): String? =
        activity.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.coerceToText(activity)?.toString()

    override fun shareLog(file: File) {
        val uri = FileProvider.getUriForFile(activity, "${BuildConfig.APPLICATION_ID}.files", file)
        val intent = Intent(Intent.ACTION_SEND).setType("text/plain")
            .putExtra(Intent.EXTRA_STREAM, uri)
            .putExtra(Intent.EXTRA_SUBJECT, file.name)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        activity.startActivity(Intent.createChooser(intent, file.name))
    }

    override fun describeLocation(kind: StorageKind, dirRef: String?): String = storage.describe(kind, dirRef)

    override fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String? =
        storage.resolveDirRef(kind, configured, hideDefault)

    @Composable
    override fun notificationPermission(tick: Int): PermissionInfo? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return null
        var granted by remember(tick) {
            mutableStateOf(ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED)
        }
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it }
        return PermissionInfo(Res.string.perm_notifications, Res.string.perm_notifications_desc, granted) {
            launcher.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    @SuppressLint("BatteryLife")
    @Composable
    override fun systemPermissions(tick: Int): List<PermissionInfo> {
        val power = activity.getSystemService(PowerManager::class.java)
        val batteryOk = remember(tick) { power.isIgnoringBatteryOptimizations(activity.packageName) }
        val filesOk = remember(tick) { storage.hasAllFilesAccess() }
        val alarmsOk = remember(tick) { scheduler.canScheduleExact() }
        return buildList {
            add(PermissionInfo(Res.string.perm_battery, Res.string.perm_battery_desc, batteryOk) {
                launch(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${activity.packageName}")))
            })
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                add(PermissionInfo(Res.string.perm_all_files, Res.string.perm_all_files_desc, filesOk) { launch(storage.allFilesAccessIntent()) })
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                add(PermissionInfo(Res.string.perm_alarms, Res.string.perm_alarms_desc, alarmsOk) { launch(scheduler.exactAlarmSettingsIntent()) })
            }
        }
    }

    private fun launch(intent: Intent?) {
        intent?.let { runCatching { activity.startActivity(it) } }
    }

    @Composable
    override fun rememberStorageAccess(): (StorageKind, () -> Unit) -> Unit {
        var pending by remember { mutableStateOf<(() -> Unit)?>(null) }
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
            pending?.invoke()
            pending = null
        }
        return { kind, then ->
            if (storage.needsLegacyWritePermission(kind)) {
                pending = then
                launcher.launch(Manifest.permission.WRITE_EXTERNAL_STORAGE)
            } else {
                then()
            }
        }
    }

    @Composable
    override fun rememberFilePicker(onPicked: (String, Boolean) -> Unit): () -> Unit {
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                storage.persistDocument(uri)
                onPicked(uri.toString(), true)
            }
        }
        return { launcher.launch(arrayOf("*/*")) }
    }

    @Composable
    override fun rememberBytesPicker(most: Int, onPicked: (ByteArray?) -> Unit): () -> Unit {
        val scope = rememberCoroutineScope()
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) scope.launch {
                onPicked(withContext(Dispatchers.IO) { bytesOf(uri, most) })
            }
        }
        return { launcher.launch(arrayOf("*/*")) }
    }

    @Composable
    override fun rememberNamedPicker(most: Int, onPicked: (String, ByteArray?) -> Unit): () -> Unit {
        val scope = rememberCoroutineScope()
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) scope.launch {
                val (name, bytes) = withContext(Dispatchers.IO) { nameOf(uri) to bytesOf(uri, most) }
                onPicked(name, bytes)
            }
        }
        return { launcher.launch(arrayOf("*/*")) }
    }

    @Composable
    override fun rememberTorrentPickers(scope: CoroutineScope, onStart: () -> Unit, onPicked: (PickedTorrents) -> Unit): Pair<() -> Unit, () -> Unit> {
        fun take(list: () -> List<Pair<String, Uri>>) {
            onStart()
            scope.launch { onPicked(withContext(Dispatchers.IO) { torrentsOf(runCatching(list).getOrDefault(emptyList())) }) }
        }
        val files = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            if (uris.isNotEmpty()) take { uris.map { nameOf(it) to it } }
        }
        val folder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
            if (tree != null) take { filesIn(tree) }
        }
        return Pair({ files.launch(arrayOf("*/*")) }, { folder.launch(null) })
    }

    private fun nameOf(uri: Uri): String = runCatching {
        activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
    }.getOrNull() ?: uri.lastPathSegment.orEmpty().substringAfterLast('/')

    private fun bytesOf(uri: Uri, most: Int): ByteArray? =
        runCatching { activity.contentResolver.openInputStream(uri)!!.use { readUpTo(it, most) } }.getOrNull()

    /** The files right inside the folder. */
    private fun filesIn(tree: Uri): List<Pair<String, Uri>> {
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        val columns = arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME)
        return activity.contentResolver.query(children, columns, null, null, null)?.use { c ->
            buildList {
                while (c.moveToNext()) {
                    val name = c.getString(1) ?: continue
                    add(name to DocumentsContract.buildDocumentUriUsingTree(tree, c.getString(0)))
                }
            }
        }.orEmpty()
    }

    private fun torrentsOf(all: List<Pair<String, Uri>>): PickedTorrents {
        val files = ImportFiles()
        val torrents = all.filter { (name, _) -> name.endsWith(".torrent", ignoreCase = true) }
        var count = 0
        var room = MAX_TORRENTS_BYTES
        for ((name, uri) in torrents.take(MAX_TORRENTS)) {
            val bytes = bytesOf(uri, minOf(room, MAX_TORRENT_BYTES)) ?: continue
            files.add(name, bytes)
            room -= bytes.size
            count++
        }
        return PickedTorrents(files, count, torrents.size - count)
    }

    @Composable
    override fun rememberSendPicker(onPicked: (List<FfiShareFile>) -> Unit): () -> Unit {
        val scope = rememberCoroutineScope()
        val launcher = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            if (uris.isNotEmpty()) scope.launch {
                val files = activity.app.sharedFiles.hold(uris) { toast(str(it)) }
                if (files.isNotEmpty()) onPicked(files)
            }
        }
        return { launcher.launch(arrayOf("*/*")) }
    }

    private fun readUpTo(from: InputStream, most: Int): ByteArray? {
        val out = ByteArrayOutputStream()
        val part = ByteArray(64 * 1024)
        while (true) {
            val read = from.read(part)
            if (read < 0) return out.toByteArray()
            if (out.size() + read > most) return null
            out.write(part, 0, read)
        }
    }

    @Composable
    override fun rememberBackupFiles(text: () -> String, onSaved: (Boolean) -> Unit, onRead: (String) -> Unit): Pair<() -> Unit, () -> Unit> {
        val save = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("application/json")) { uri ->
            if (uri != null) {
                onSaved(runCatching { activity.contentResolver.openOutputStream(uri, "wt")!!.use { it.write(text().toByteArray()) } }.isSuccess)
            }
        }
        val open = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                runCatching { activity.contentResolver.openInputStream(uri)!!.use { it.readBytes().decodeToString() } }.onSuccess(onRead)
            }
        }
        return Pair({ save.launch("saganak-backup.json") }, { open.launch(arrayOf("application/json", "*/*")) })
    }

    @Composable
    override fun LocationChooser(hideDefault: Boolean, onChosen: (StorageKind, String?) -> Unit, onDismiss: () -> Unit) {
        LocationChooserDialog(storage, hideDefault, onChosen, onDismiss)
    }

    @Composable
    override fun VerifyDialog(url: String, onResult: (VerifyResult) -> Unit, onDismiss: () -> Unit) {
        Dialog(
            onDismissRequest = onDismiss,
            properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
        ) {
            BackPeek(onDismiss) { VerifyPage(logger, url, null, onResult = onResult, onBack = onDismiss) }
        }
    }

    @Composable
    override fun BackGesture(enabled: Boolean, onProgress: suspend (Float) -> Unit, onCancel: suspend () -> Unit, onBack: () -> Unit) {
        val progress by rememberUpdatedState(onProgress)
        val cancel by rememberUpdatedState(onCancel)
        val back by rememberUpdatedState(onBack)
        val scope = rememberCoroutineScope()
        PredictiveBackHandler(enabled) { events ->
            val motion = motionOn()
            try {
                events.collect { if (motion) progress(it.progress.coerceIn(0f, 1f)) }
                back()
            } catch (cancelled: CancellationException) {
                scope.launch { cancel() }
                throw cancelled
            }
        }
    }
}
