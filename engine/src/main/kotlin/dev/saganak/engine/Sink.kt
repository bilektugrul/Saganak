package dev.saganak.engine

import java.io.Closeable
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.StandardOpenOption

/**
 * A positional write target. Several threads can write to different positions at the same time.
 * On Android both file paths and SAF (ParcelFileDescriptor) are wrapped by this interface.
 */
interface RandomAccessSink : Closeable {
    @Throws(IOException::class)
    fun write(position: Long, buffer: ByteBuffer)

    /** Forces written data to persistent storage (before a checkpoint). */
    @Throws(IOException::class)
    fun sync()

    /** Truncates/extends the file to the given size. Silently ignored if unsupported. */
    @Throws(IOException::class)
    fun truncate(size: Long)
}

/** A [FileChannel]-based sink. FileChannel's positional writes are thread-safe. */
open class FileChannelSink(
    private val channel: FileChannel,
    private val onClose: () -> Unit = {},
) : RandomAccessSink {

    override fun write(position: Long, buffer: ByteBuffer) {
        var pos = position
        while (buffer.hasRemaining()) {
            pos += channel.write(buffer, pos)
        }
    }

    override fun sync() {
        channel.force(false)
    }

    override fun truncate(size: Long) {
        try {
            if (channel.size() > size) channel.truncate(size)
        } catch (_: IOException) {
            // Some SAF providers don't support truncation
        }
    }

    override fun close() {
        try {
            runCatching { channel.force(false) }
            channel.close()
        } finally {
            onClose()
        }
    }

    companion object {
        fun open(file: File, preallocate: Long = -1): FileChannelSink {
            file.parentFile?.mkdirs()
            // On a non-sparse file Windows zero-fills every byte in between before writing at a far position; on a large
            // file this takes minutes and can't be interrupted. The sparse flag can only be given when the file is created.
            if (!file.exists()) {
                runCatching { FileChannel.open(file.toPath(), StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE, StandardOpenOption.SPARSE).close() }
            }
            val raf = RandomAccessFile(file, "rw")
            if (preallocate > 0 && raf.length() < preallocate) {
                // Sparse file: fails early if there's no space
                runCatching { raf.setLength(preallocate) }
            }
            return FileChannelSink(raf.channel) { raf.close() }
        }
    }
}
