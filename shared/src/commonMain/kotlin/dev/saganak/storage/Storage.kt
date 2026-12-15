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

    /** Deletes the item's files; returns those still there afterwards. */
    fun deleteFiles(item: DownloadItem): List<String> {
        val target = runCatching { target(item) }.getOrNull() ?: return emptyList()
        return listOfNotNull(item.partRef, item.fileRef).filter { ref ->
            runCatching { target.delete(ref) }
            runCatching { target.exists(ref) }.getOrDefault(false)
        }
    }
}
