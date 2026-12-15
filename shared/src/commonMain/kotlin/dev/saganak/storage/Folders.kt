package dev.saganak.storage

import java.io.File

object Folders {

    fun isHiddenPath(dir: File): Boolean {
        var f: File? = dir
        while (f != null) {
            if (f.name.startsWith(".")) return true
            f = f.parentFile
        }
        return false
    }

    /** Puts `.nomedia` in every parent folder starting with a dot; media apps don't list the content. */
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

    /** Creates a folder; if [hidden], adds a dot in front of the name and writes `.nomedia`. */
    fun createFolder(parent: File, name: String, hidden: Boolean): File? {
        val clean = name.trim().trimStart('.').replace(Regex("[\\\\/:*?\"<>|]"), "_")
        if (clean.isEmpty()) return null
        val dir = File(parent, if (hidden) ".$clean" else clean)
        if (!dir.isDirectory && !dir.mkdirs()) return null
        if (hidden) ensureNoMediaForHidden(dir)
        return dir
    }
}
