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
