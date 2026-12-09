package dev.saganak.ui

import dev.saganak.core.str
import dev.saganak.resources.*
import dev.saganak.resources.Res
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.widget.Toast
import dev.saganak.data.DownloadItem
import dev.saganak.storage.StorageManager

object FileActions {

    fun open(context: Context, storage: StorageManager, item: DownloadItem) {
        val uri = storage.contentUri(item)
        if (uri == null) {
            Toast.makeText(context, str(Res.string.toast_file_missing), Toast.LENGTH_SHORT).show()
            return
        }
        val type = item.mimeType?.substringBefore(';') ?: context.contentResolver.getType(uri) ?: "*/*"
        val intent = Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            context.startActivity(Intent.createChooser(intent, item.fileName))
        } catch (e: ActivityNotFoundException) {
            Toast.makeText(context, str(Res.string.toast_no_app), Toast.LENGTH_SHORT).show()
        }
    }

    fun share(context: Context, storage: StorageManager, item: DownloadItem) {
        val uri = storage.contentUri(item)
        val intent = Intent(Intent.ACTION_SEND)
        if (uri != null) {
            intent.setType(item.mimeType?.substringBefore(';') ?: "*/*")
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        } else {
            intent.setType("text/plain").putExtra(Intent.EXTRA_TEXT, item.url)
        }
        context.startActivity(Intent.createChooser(intent, item.fileName))
    }

    fun copy(context: Context, text: String) {
        val cm = context.getSystemService(ClipboardManager::class.java)
        cm.setPrimaryClip(ClipData.newPlainText("url", text))
        Toast.makeText(context, str(Res.string.toast_copied), Toast.LENGTH_SHORT).show()
    }
}
