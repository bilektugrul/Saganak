package dev.saganak.engine

import java.io.Closeable
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.channels.FileChannel

/**
 * Konumlu yazma hedefi. Birden fazla iş parçacığı farklı konumlara aynı anda yazabilir.
 * Android tarafında hem dosya yolu hem de SAF (ParcelFileDescriptor) bu arayüzle sarılır.
 */
interface RandomAccessSink : Closeable {
    @Throws(IOException::class)
    fun write(position: Long, buffer: ByteBuffer)

    /** Yazılan veriyi kalıcı depolamaya zorlar (checkpoint öncesi). */
    @Throws(IOException::class)
    fun sync()

    /** Dosyayı verilen boyuta keser/uzatır. Desteklenmiyorsa sessizce yok sayılır. */
    @Throws(IOException::class)
    fun truncate(size: Long)
}

/** [FileChannel] tabanlı sink. FileChannel'ın konumlu yazmaları iş parçacığı güvenlidir. */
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
            // Bazı SAF sağlayıcıları kesmeyi desteklemez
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
            val raf = RandomAccessFile(file, "rw")
            if (preallocate > 0 && raf.length() < preallocate) {
                // Seyrek dosya: alan yoksa erken hata verir
                runCatching { raf.setLength(preallocate) }
            }
            return FileChannelSink(raf.channel) { raf.close() }
        }
    }
}
