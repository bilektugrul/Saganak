package dev.saganak.storage

import android.Manifest
import android.content.Context
import android.content.Intent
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
import dev.saganak.engine.FileCategory
import java.io.File

class StorageManager(private val context: Context) {

    val authority: String = "${context.packageName}.files"

    fun downloadsDir(): File = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)

    fun externalRoot(): File = Environment.getExternalStorageDirectory()

    fun defaultDir(hidden: Boolean): File = File(downloadsDir(), if (hidden) ".$APP_FOLDER" else APP_FOLDER)

    fun vaultDir(): File = File(context.filesDir, "vault")

    /** Ayarlardaki konumu indirme kaydına yazılacak klasör ref'ine çevirir. */
    fun resolveDirRef(kind: StorageKind, configured: String?, hideDefault: Boolean): String? = when (kind) {
        StorageKind.DEFAULT -> defaultDir(hideDefault).absolutePath
        StorageKind.PATH -> configured ?: defaultDir(hideDefault).absolutePath
        StorageKind.SAF -> configured
        StorageKind.VAULT -> vaultDir().absolutePath
    }

    fun target(item: DownloadItem): DownloadTarget {
        val base = item.dirRef
        return when (item.storageKind) {
            StorageKind.SAF -> SafTarget(context, Uri.parse(requireNotNull(base) { "SAF klasörü seçilmemiş" }), item.subDir)
            StorageKind.VAULT -> FileTarget(context, File(base ?: vaultDir().absolutePath).withSub(item.subDir), scanMedia = false)
            StorageKind.DEFAULT, StorageKind.PATH -> {
                val dir = File(base ?: defaultDir(false).absolutePath).withSub(item.subDir)
                FileTarget(context, dir, scanMedia = !isHiddenPath(dir))
            }
        }
    }

    private fun File.withSub(sub: String?) = if (sub.isNullOrBlank()) this else File(this, sub)

    fun categoryFolder(category: FileCategory): String = when (category) {
        FileCategory.VIDEO -> "Video"
        FileCategory.MUSIC -> "Müzik"
        FileCategory.DOCUMENT -> "Belgeler"
        FileCategory.ARCHIVE -> "Arşivler"
        FileCategory.APP -> "Uygulamalar"
        FileCategory.IMAGE -> "Görseller"
        FileCategory.OTHER -> "Diğer"
    }

    /** Kullanıcıya gösterilecek kısa konum metni. */
    fun describe(kind: StorageKind, dirRef: String?): String = when (kind) {
        StorageKind.SAF -> dirRef?.let { describeTree(Uri.parse(it)) } ?: "—"
        StorageKind.VAULT -> "Özel kasa"
        else -> dirRef?.removePrefix(externalRoot().absolutePath)?.ifBlank { "/" } ?: "—"
    }

    private fun describeTree(uri: Uri): String = runCatching {
        val id = DocumentsContract.getTreeDocumentId(uri)
        val volume = id.substringBefore(':')
        val path = id.substringAfter(':', "")
        (if (volume == "primary") "" else "[$volume] ") + "/" + path
    }.getOrElse { DocumentFile.fromTreeUri(context, uri)?.name ?: uri.toString() }

    fun persistTree(uri: Uri) {
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        runCatching { context.contentResolver.takePersistableUriPermission(uri, flags) }
    }

    fun hasAllFilesAccess(): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) Environment.isExternalStorageManager()
        else hasLegacyWritePermission()

    fun hasLegacyWritePermission(): Boolean =
        ContextCompat.checkSelfPermission(context, Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED

    /** Android 9 ve altında ortak klasörlere yazmak için çalışma zamanı izni gerekir. */
    fun needsLegacyWritePermission(kind: StorageKind): Boolean =
        Build.VERSION.SDK_INT < Build.VERSION_CODES.Q &&
            (kind == StorageKind.DEFAULT || kind == StorageKind.PATH) && !hasLegacyWritePermission()

    fun allFilesAccessIntent(): Intent? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R)
            Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${context.packageName}"))
        else null

    /** Bitmiş bir dosya için görüntüleme/paylaşma Uri'si. */
    fun contentUri(item: DownloadItem): Uri? {
        val ref = item.fileRef ?: return null
        if (item.storageKind == StorageKind.SAF) return Uri.parse(ref)
        val file = File(ref)
        if (!file.exists()) return null
        return runCatching { FileProvider.getUriForFile(context, authority, file) }.getOrNull()
    }

    fun fileExists(item: DownloadItem): Boolean {
        val ref = item.fileRef ?: return false
        return if (item.storageKind == StorageKind.SAF) target(item).exists(ref) else File(ref).exists()
    }

    fun deleteFiles(item: DownloadItem) {
        val target = runCatching { target(item) }.getOrNull() ?: return
        item.partRef?.let { target.delete(it) }
        item.fileRef?.let { target.delete(it) }
    }

    companion object {
        const val APP_FOLDER = "Sağanak"

        fun isHiddenPath(dir: File): Boolean {
            var f: File? = dir
            while (f != null) {
                if (f.name.startsWith(".")) return true
                f = f.parentFile
            }
            return false
        }

        /** Nokta ile başlayan her üst klasöre `.nomedia` koyar; medya uygulamaları içeriği listelemez. */
        fun ensureNoMediaForHidden(dir: File) {
            var f: File? = dir
            while (f != null) {
                if (f.name.startsWith(".") && f.isDirectory) {
                    val marker = File(f, ".nomedia")
                    if (!marker.exists()) runCatching { marker.createNewFile() }
                }
                f = f.parentFile
            }
        }

        /** Klasör oluşturur; [hidden] ise adın başına nokta ekler ve `.nomedia` yazar. */
        fun createFolder(parent: File, name: String, hidden: Boolean): File? {
            val clean = name.trim().trimStart('.').replace(Regex("[\\\\/:*?\"<>|]"), "_")
            if (clean.isEmpty()) return null
            val dir = File(parent, if (hidden) ".$clean" else clean)
            if (!dir.isDirectory && !dir.mkdirs()) return null
            if (hidden) ensureNoMediaForHidden(dir)
            return dir
        }
    }
}
