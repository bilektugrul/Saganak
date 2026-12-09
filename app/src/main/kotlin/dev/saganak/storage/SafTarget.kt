package dev.saganak.storage

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.provider.DocumentsContract
import androidx.documentfile.provider.DocumentFile
import dev.saganak.data.ConflictPolicy
import dev.saganak.engine.FileChannelSink
import dev.saganak.engine.FileNames
import dev.saganak.engine.RandomAccessSink
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream

class SafTarget(
    private val context: Context,
    private val treeUri: Uri,
    private val subDir: String?,
) : DownloadTarget {

    private val resolver: ContentResolver get() = context.contentResolver

    private fun dir(): DocumentFile {
        val root = DocumentFile.fromTreeUri(context, treeUri)
            ?.takeIf { it.canWrite() } ?: throw IOException("Klasöre erişim izni yok; klasörü yeniden seçin")
        if (subDir.isNullOrBlank()) return root
        return root.findFile(subDir)?.takeIf { it.isDirectory }
            ?: root.createDirectory(subDir)
            ?: throw IOException("Alt klasör oluşturulamadı: $subDir")
    }

    override fun prepare(desiredName: String, policy: ConflictPolicy): DownloadTarget.Prepared {
        val dir = dir()
        val names = dir.listFiles().mapNotNull { it.name }.toHashSet()
        val name = when (policy) {
            ConflictPolicy.RENAME -> FileNames.uniqueName(desiredName) { it in names || "$it.part" in names }
            ConflictPolicy.OVERWRITE -> desiredName
        }
        val partName = FileNames.uniqueName("$name.part") { it in names }
        val part = dir.createFile("application/octet-stream", partName)
            ?: throw IOException("Dosya oluşturulamadı: $partName")
        return DownloadTarget.Prepared(name, part.uri.toString())
    }

    override fun exists(ref: String): Boolean =
        runCatching { DocumentFile.fromSingleUri(context, Uri.parse(ref))?.exists() == true }.getOrDefault(false)

    override fun openSink(partRef: String, preallocate: Long): RandomAccessSink {
        val pfd = try {
            resolver.openFileDescriptor(Uri.parse(partRef), "rw")
        } catch (e: FileNotFoundException) {
            throw IOException("Dosya açılamadı: ${e.message}", e)
        } catch (e: SecurityException) {
            throw IOException("Klasöre erişim izni yok; klasörü yeniden seçin", e)
        } ?: throw IOException("Dosya açılamadı")
        val out = FileOutputStream(pfd.fileDescriptor)
        val channel = out.channel
        try {
            channel.size()
        } catch (e: IOException) {
            out.close(); pfd.close()
            throw IOException("Bu depolama sağlayıcısı konumlu yazmayı desteklemiyor", e)
        }
        return FileChannelSink(channel) {
            runCatching { out.close() }
            runCatching { pfd.close() }
        }
    }

    override fun openInput(ref: String): InputStream =
        resolver.openInputStream(Uri.parse(ref)) ?: throw IOException("Dosya okunamadı")

    override fun finish(partRef: String, name: String, policy: ConflictPolicy): DownloadTarget.Prepared {
        val dir = dir()
        val existing = dir.listFiles().filter { it.name != null }.associateBy { it.name!! }
        val finalName = when (policy) {
            ConflictPolicy.RENAME -> FileNames.uniqueName(name) { it in existing }
            ConflictPolicy.OVERWRITE -> name.also { existing[it]?.delete() }
        }
        val renamed = try {
            DocumentsContract.renameDocument(resolver, Uri.parse(partRef), finalName)
        } catch (e: Exception) {
            throw IOException("Dosya yeniden adlandırılamadı: ${e.message}", e)
        } ?: Uri.parse(partRef)
        val actual = DocumentFile.fromSingleUri(context, renamed)?.name ?: finalName
        return DownloadTarget.Prepared(actual, renamed.toString())
    }

    override fun delete(ref: String) {
        runCatching { DocumentsContract.deleteDocument(resolver, Uri.parse(ref)) }
    }
}
