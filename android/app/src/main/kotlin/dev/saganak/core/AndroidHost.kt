package dev.saganak.core

import android.content.Context
import android.media.MediaScannerConnection
import android.net.Uri
import android.provider.DocumentsContract
import androidx.documentfile.provider.DocumentFile
import dev.saganak.core.ffi.FfiDownload
import dev.saganak.core.ffi.Host
import dev.saganak.core.ffi.HostException
import dev.saganak.service.DownloadService
import dev.saganak.service.Notifier

/** What the Rust core asks of Android: notifications, staying alive, alarms and picked folders. */
class AndroidHost(
    private val context: Context,
    private val notifier: () -> Notifier,
    private val scheduler: AlarmScheduler,
) : Host {

    private fun fail(reason: String): Nothing = throw HostException.Failed(reason)

    override fun completed(download: FfiDownload) = notifier().completed(download.toItem())
    override fun failed(download: FfiDownload) = notifier().failed(download.toItem())
    override fun reviewNeeded(download: FfiDownload, missing: Int) = notifier().reviewNeeded(download.toItem(), missing)
    override fun cancelNotification(id: Long) = notifier().cancel(id)
    override fun resumeNeeded(timeout: Boolean) = notifier().resumeNeeded(timeout)

    override fun keepAlive(): Boolean = DownloadService.isRunning || DownloadService.start(context)

    override fun schedule(id: Long, at: Long) = scheduler.schedule(id, at)
    override fun cancelSchedule(id: Long) = scheduler.cancel(id)

    override fun scan(path: String) {
        MediaScannerConnection.scanFile(context, arrayOf(path), null, null)
    }

    private fun folder(tree: String, subDir: String?): DocumentFile {
        val root = DocumentFile.fromTreeUri(context, Uri.parse(tree))?.takeIf { it.canWrite() }
            ?: fail("No access to the folder; choose the folder again")
        if (subDir.isNullOrBlank()) return root
        return root.findFile(subDir)?.takeIf { it.isDirectory }
            ?: root.createDirectory(subDir)
            ?: fail("Could not create subfolder: $subDir")
    }

    override fun safNames(tree: String, subDir: String?): List<String> =
        folder(tree, subDir).listFiles().mapNotNull { it.name }

    override fun safCreate(tree: String, subDir: String?, name: String): String =
        folder(tree, subDir).createFile("application/octet-stream", name)?.uri?.toString() ?: fail("Could not create file: $name")

    override fun safOpen(uri: String, write: Boolean): Int {
        val pfd = try {
            context.contentResolver.openFileDescriptor(Uri.parse(uri), if (write) "rw" else "r")
        } catch (e: SecurityException) {
            fail("No access to the folder; choose the folder again")
        } catch (e: Exception) {
            fail("Could not open file: ${e.message}")
        } ?: fail("Could not open file")
        return pfd.detachFd()
    }

    override fun safExists(uri: String): Boolean =
        runCatching { DocumentFile.fromSingleUri(context, Uri.parse(uri))?.exists() == true }.getOrDefault(false)

    override fun safRename(uri: String, name: String): String {
        val renamed = try {
            DocumentsContract.renameDocument(context.contentResolver, Uri.parse(uri), name)
        } catch (e: Exception) {
            fail("Could not rename file: ${e.message}")
        }
        return (renamed ?: Uri.parse(uri)).toString()
    }

    override fun safDelete(uri: String) {
        runCatching { DocumentsContract.deleteDocument(context.contentResolver, Uri.parse(uri)) }
    }
}
