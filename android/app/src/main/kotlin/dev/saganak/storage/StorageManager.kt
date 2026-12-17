package dev.saganak.storage

import android.Manifest
import android.content.Context
import android.content.Intent
import android.media.MediaScannerConnection
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.Settings
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.documentfile.provider.DocumentFile
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
import java.io.File

class StorageManager(private val context: Context) {

    val authority: String = "${context.packageName}.files"

    fun downloadsDir(): File = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)

    fun externalRoot(): File = Environment.getExternalStorageDirectory()

    fun defaultDir(hidden: Boolean): File = File(downloadsDir(), if (hidden) ".$APP_FOLDER" else APP_FOLDER)

    fun vaultDir(): File = File(context.filesDir, "vault")

    /** Turns the location in settings into the folder ref written to the download record. */
    fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String? = when (kind) {
        StorageKind.DEFAULT -> defaultDir(hideDefault).absolutePath
        StorageKind.PATH -> configured ?: defaultDir(hideDefault).absolutePath
        StorageKind.SAF -> configured
        StorageKind.VAULT -> vaultDir().absolutePath
    }

    /** A short location text shown to the user. */
    fun describe(kind: StorageKind, dirRef: String?): String = when (kind) {
        StorageKind.SAF -> dirRef?.let { describeTree(Uri.parse(it)) } ?: "—"
        StorageKind.VAULT -> "Private vault"
        else -> dirRef?.removePrefix(externalRoot().absolutePath)?.ifBlank { "/" } ?: "—"
    }

    private fun describeTree(uri: Uri): String = runCatching {
        val id = DocumentsContract.getTreeDocumentId(uri)
        val volume = id.substringBefore(':')
        val path = id.substringAfter(':', "")
        (if (volume == "primary") "" else "[$volume] ") + "/" + path
    }.getOrElse { DocumentFile.fromTreeUri(context, uri)?.name ?: uri.toString() }

    /** Keeps access to a picked file across restarts; write access when the provider grants it, so it can be deleted. */
    fun persistDocument(uri: Uri) {
        val read = Intent.FLAG_GRANT_READ_URI_PERMISSION
        runCatching { context.contentResolver.takePersistableUriPermission(uri, read or Intent.FLAG_GRANT_WRITE_URI_PERMISSION) }
            .onFailure { runCatching { context.contentResolver.takePersistableUriPermission(uri, read) } }
    }

    fun persistTree(uri: Uri) {
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        runCatching { context.contentResolver.takePersistableUriPermission(uri, flags) }
    }

    fun hasAllFilesAccess(): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) Environment.isExternalStorageManager()
        else hasLegacyWritePermission()

    fun hasLegacyWritePermission(): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED

    /** On Android 9 and below, a runtime permission is needed to write to shared folders. */
    fun needsLegacyWritePermission(kind: StorageKind): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.Q &&
            (kind == StorageKind.DEFAULT || kind == StorageKind.PATH) && !hasLegacyWritePermission()

    fun allFilesAccessIntent(): Intent? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R)
            Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${context.packageName}"))
        else null

    /** A view/share Uri for a finished file. */
    fun contentUri(item: DownloadItem): Uri? {
        val ref = item.fileRef ?: return null
        if (item.storageKind == StorageKind.SAF) return Uri.parse(ref)
        val file = File(ref)
        if (!file.exists()) return null
        return runCatching { FileProvider.getUriForFile(context, authority, file) }.getOrNull()
    }

    /** The download's folder as a document the system file manager can open; null for the private vault. */
    fun folderUri(item: DownloadItem): Uri? = runCatching {
        when (item.storageKind) {
            StorageKind.SAF -> item.dirRef?.let { Uri.parse(it) }?.let { tree ->
                DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
            }
            StorageKind.VAULT -> null
            StorageKind.DEFAULT, StorageKind.PATH -> {
                val folder = item.fileRef?.let { File(it).parentFile } ?: item.dirRef?.let { File(it) } ?: return@runCatching null
                val root = Environment.getExternalStorageDirectory().absolutePath
                val relative = folder.absolutePath.removePrefix(root).trimStart('/')
                if (!folder.absolutePath.startsWith(root)) return@runCatching null
                DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:$relative")
            }
        }
    }.getOrNull()

    fun fileExists(item: DownloadItem): Boolean {
        val ref = item.fileRef ?: return false
        return if (item.storageKind == StorageKind.SAF) {
            runCatching { DocumentFile.fromSingleUri(context, Uri.parse(ref))?.exists() == true }.getOrDefault(false)
        } else {
            File(ref).exists()
        }
    }

    companion object {
        const val APP_FOLDER = "Sağanak"
    }
}
