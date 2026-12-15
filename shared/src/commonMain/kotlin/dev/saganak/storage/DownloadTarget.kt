package dev.saganak.storage

import dev.saganak.data.ConflictPolicy
import dev.saganak.engine.FileChannelSink
import dev.saganak.engine.FileNames
import dev.saganak.engine.RandomAccessSink
import java.io.File
import java.io.IOException
import java.io.InputStream

/** The folder where the temporary (.part) and final files live. Refs are file paths or document Uris. */
interface DownloadTarget {
    /** Picks the final name to use and creates an empty .part file. */
    @Throws(IOException::class)
    fun prepare(desiredName: String, policy: ConflictPolicy): Prepared

    fun exists(ref: String): Boolean

    @Throws(IOException::class)
    fun openSink(partRef: String, preallocate: Long): RandomAccessSink

    @Throws(IOException::class)
    fun openInput(ref: String): InputStream

    /** Moves the .part file to its final name; returns the final ref and the actual name. */
    @Throws(IOException::class)
    fun finish(partRef: String, name: String, policy: ConflictPolicy): Prepared

    fun delete(ref: String)

    data class Prepared(val name: String, val ref: String)
}

class FileTarget(
    private val dir: File,
    private val onFinished: (File) -> Unit = {},
) : DownloadTarget {

    private fun ensureDir() {
        if (!dir.isDirectory && !dir.mkdirs() && !dir.isDirectory) throw IOException("Could not create folder: ${dir.path}")
        Folders.ensureNoMediaForHidden(dir)
    }

    override fun prepare(desiredName: String, policy: ConflictPolicy): DownloadTarget.Prepared {
        ensureDir()
        val name = when (policy) {
            ConflictPolicy.RENAME -> FileNames.uniqueName(desiredName) { File(dir, it).exists() || File(dir, "$it.part").exists() }
            ConflictPolicy.OVERWRITE -> desiredName
        }
        val part = File(dir, FileNames.uniqueName("$name.part") { File(dir, it).exists() })
        if (!part.createNewFile() && !part.exists()) throw IOException("Could not create file: ${part.path}")
        return DownloadTarget.Prepared(name, part.absolutePath)
    }

    override fun exists(ref: String) = File(ref).exists()

    override fun openSink(partRef: String, preallocate: Long): RandomAccessSink {
        ensureDir()
        return FileChannelSink.open(File(partRef), preallocate)
    }

    override fun openInput(ref: String): InputStream = File(ref).inputStream()

    override fun finish(partRef: String, name: String, policy: ConflictPolicy): DownloadTarget.Prepared {
        val part = File(partRef)
        val finalName = when (policy) {
            ConflictPolicy.RENAME -> FileNames.uniqueName(name) { File(dir, it).exists() }
            ConflictPolicy.OVERWRITE -> name.also { File(dir, it).takeIf { f -> f.exists() }?.delete() }
        }
        val dest = File(dir, finalName)
        if (!part.renameTo(dest)) {
            part.copyTo(dest, overwrite = true)
            part.delete()
        }
        onFinished(dest)
        return DownloadTarget.Prepared(finalName, dest.absolutePath)
    }

    override fun delete(ref: String) {
        File(ref).delete()
    }
}
