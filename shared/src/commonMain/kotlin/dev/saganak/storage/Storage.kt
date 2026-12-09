package dev.saganak.storage

import dev.saganak.data.DownloadItem
import dev.saganak.engine.FileCategory

interface Storage {

    fun target(item: DownloadItem): DownloadTarget

    fun categoryFolder(category: FileCategory): String = when (category) {
        FileCategory.VIDEO -> "Video"
        FileCategory.MUSIC -> "Müzik"
        FileCategory.DOCUMENT -> "Belgeler"
        FileCategory.ARCHIVE -> "Arşivler"
        FileCategory.APP -> "Uygulamalar"
        FileCategory.IMAGE -> "Görseller"
        FileCategory.OTHER -> "Diğer"
    }

    fun deleteFiles(item: DownloadItem) {
        val target = runCatching { target(item) }.getOrNull() ?: return
        item.partRef?.let { target.delete(it) }
        item.fileRef?.let { target.delete(it) }
    }
}
