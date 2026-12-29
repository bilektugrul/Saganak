package dev.saganak.storage

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.resources.Res
import dev.saganak.resources.send_files_most
import dev.saganak.resources.send_not_direct
import dev.saganak.ui.MAX_SENT_FILES
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.StringResource

/**
 * Files other apps handed over, kept open to be sent to a paired device: what lets the app read them may end with the
 * screen they came to.
 */
class SharedFiles(private val context: Context, private val controller: DownloadController) {

    /** All of [uris] or none; [onRefused] says why. */
    suspend fun hold(uris: List<Uri>, onRefused: (StringResource) -> Unit): List<FfiShareFile> {
        if (uris.size > MAX_SENT_FILES) {
            onRefused(Res.string.send_files_most)
            return emptyList()
        }
        val held = ArrayList<FfiShareFile>()
        val all = withContext(Dispatchers.IO) { uris.all { uri -> open(uri)?.let(held::add) == true } }
        if (all) return held
        controller.releaseShared(held)
        onRefused(Res.string.send_not_direct)
        return emptyList()
    }

    private fun open(uri: Uri): FfiShareFile? {
        // Another app must not have Sağanak send its own files, nor ones only Sağanak can read by their path.
        if (uri.scheme != "content" || uri.host == "${context.packageName}.files") return null
        return runCatching {
            val file = context.contentResolver.openFileDescriptor(uri, "r") ?: return null
            controller.holdShared(file.detachFd(), nameOf(uri))
        }.getOrNull()
    }

    private fun nameOf(uri: Uri): String {
        val named = runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        }.getOrNull()
        return named?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() } ?: "file"
    }
}
