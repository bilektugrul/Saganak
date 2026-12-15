package dev.saganak.storage

import dev.saganak.data.DownloadItem
import dev.saganak.engine.FileCategory

interface Storage {

    fun target(item: DownloadItem): DownloadTarget

    fun categoryFolder(category: FileCategory): String = when (category) {
        FileCategory.VIDEO -> "Video"
        FileCategory.MUSIC -> "Music"
        FileCategory.DOCUMENT -> "Documents"
        FileCategory.ARCHIVE -> "Archives"
        FileCategory.APP -> "Apps"
        FileCategory.IMAGE -> "Images"
        FileCategory.OTHER -> "Other"
    }

    fun deleteFiles(item: DownloadItem) {
        val target = runCatching { target(item) }.getOrNull() ?: return
        item.partRef?.let { target.delete(it) }
        item.fileRef?.let { target.delete(it) }
    }
}
