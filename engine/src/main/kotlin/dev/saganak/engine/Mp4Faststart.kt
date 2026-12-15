package dev.saganak.engine

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.nio.ByteBuffer

/**
 * Moves an MP4's index (the moov box) in front of the media data, like ffmpeg's `+faststart`, but as a plain copy whose
 * progress can be followed. Chunk offsets are shifted by the moov size; 32-bit offset tables become 64-bit ones when a
 * shifted offset wouldn't fit.
 */
object Mp4Faststart {

    private class Box(val type: String, val start: Long, val size: Long, val header: Int)

    /**
     * Writes [input] with its moov first to [output]. Returns false and writes nothing when the moov is already in front
     * of the media data or the file isn't a plain MP4. [onProgress] gets the bytes written so far.
     */
    fun rewrite(input: File, output: File, onProgress: (Long) -> Unit = {}, limit32: Long = 0xFFFFFFFFL): Boolean {
        RandomAccessFile(input, "r").use { raf ->
            val boxes = topLevel(raf)
            val moov = boxes.firstOrNull { it.type == "moov" } ?: return false
            val firstMedia = boxes.indexOfFirst { it.type == "mdat" }
            if (firstMedia < 0 || boxes.indexOf(moov) < firstMedia) return false
            if (moov.size > Int.MAX_VALUE) return false
            val moovData = ByteArray(moov.size.toInt())
            raf.seek(moov.start)
            raf.readFully(moovData)
            val head = boxes.takeWhile { it.type == "ftyp" }
            val rest = boxes.filter { it !== moov && it !in head }

            val plain = patch(moovData, convert = false, limit32) ?: return false
            val newMoov = if (plain.second) plain.first else patch(moovData, convert = true, limit32)?.first ?: return false

            output.outputStream().buffered(1 shl 20).use { out ->
                var written = 0L
                val buf = ByteArray(1 shl 20)
                fun copy(box: Box) {
                    raf.seek(box.start)
                    var left = box.size
                    while (left > 0) {
                        val n = raf.read(buf, 0, minOf(buf.size.toLong(), left).toInt())
                        if (n < 0) throw IOException("Unexpected end of file")
                        out.write(buf, 0, n)
                        left -= n
                        written += n
                        onProgress(written)
                    }
                }
                head.forEach(::copy)
                out.write(newMoov)
                written += newMoov.size
                onProgress(written)
                rest.forEach(::copy)
            }
        }
        return true
    }

    private fun topLevel(raf: RandomAccessFile): List<Box> {
        val length = raf.length()
        val boxes = ArrayList<Box>()
        var pos = 0L
        val head = ByteArray(16)
        while (pos + 8 <= length) {
            raf.seek(pos)
            raf.readFully(head, 0, 8)
            var size = ByteBuffer.wrap(head, 0, 4).int.toLong() and 0xFFFFFFFFL
            val type = String(head, 4, 4, Charsets.ISO_8859_1)
            var header = 8
            if (size == 1L) {
                raf.readFully(head, 8, 8)
                size = ByteBuffer.wrap(head, 8, 8).long
                header = 16
            } else if (size == 0L) {
                size = length - pos
            }
            if (size < header || pos + size > length) throw IOException("Broken MP4 box $type at $pos")
            boxes += Box(type, pos, size, header)
            pos += size
        }
        return boxes
    }

    /**
     * The moov with every chunk offset shifted by the size of the new moov. With [convert] all 32-bit tables become
     * 64-bit ones. Returns the bytes and whether all offsets fit, or null if the moov can't be parsed.
     */
    private fun patch(moov: ByteArray, convert: Boolean, limit32: Long): Pair<ByteArray, Boolean>? {
        val out = rebuild(moov, 0, moov.size, convert) ?: return null
        val shift = out.size.toLong()
        var fits = true
        visitTables(out, 0, out.size) { type, entries, at ->
            for (i in 0 until entries) {
                if (type == "stco") {
                    val p = at + i * 4
                    val v = (ByteBuffer.wrap(out, p, 4).int.toLong() and 0xFFFFFFFFL) + shift
                    if (v > limit32) fits = false
                    ByteBuffer.wrap(out, p, 4).putInt(v.toInt())
                } else {
                    val p = at + i * 8
                    ByteBuffer.wrap(out, p, 8).putLong(ByteBuffer.wrap(out, p, 8).long + shift)
                }
            }
        }
        return out to fits
    }

    private val CONTAINERS = setOf("moov", "trak", "mdia", "minf", "stbl", "edts", "dinf", "udta", "mvex")

    private fun children(data: ByteArray, from: Int, to: Int, each: (type: String, start: Int, size: Int, header: Int) -> Boolean): Boolean {
        var pos = from
        while (pos + 8 <= to) {
            var size = ByteBuffer.wrap(data, pos, 4).int.toLong() and 0xFFFFFFFFL
            val type = String(data, pos + 4, 4, Charsets.ISO_8859_1)
            var header = 8
            if (size == 1L) {
                if (pos + 16 > to) return false
                size = ByteBuffer.wrap(data, pos + 8, 8).long
                header = 16
            } else if (size == 0L) {
                size = (to - pos).toLong()
            }
            if (size < header || pos + size > to) return false
            if (!each(type, pos, size.toInt(), header)) return false
            pos += size.toInt()
        }
        return true
    }

    /** Copies the boxes, turning stco into co64 when [convert]; container sizes are recomputed. */
    private fun rebuild(data: ByteArray, from: Int, to: Int, convert: Boolean): ByteArray? {
        val out = java.io.ByteArrayOutputStream(to - from)
        val ok = children(data, from, to) { type, start, size, header ->
            when {
                type in CONTAINERS -> {
                    val inner = rebuild(data, start + header, start + size, convert) ?: return@children false
                    writeBox(out, type, inner)
                    true
                }
                type == "stco" && convert -> {
                    val body = start + header
                    val entries = ByteBuffer.wrap(data, body + 4, 4).int
                    val bb = ByteBuffer.allocate(8 + entries * 8)
                    bb.put(data, body, 8)
                    for (i in 0 until entries) bb.putLong(ByteBuffer.wrap(data, body + 8 + i * 4, 4).int.toLong() and 0xFFFFFFFFL)
                    writeBox(out, "co64", bb.array())
                    true
                }
                else -> {
                    out.write(data, start, size)
                    true
                }
            }
        }
        return if (ok) out.toByteArray() else null
    }

    private fun writeBox(out: java.io.ByteArrayOutputStream, type: String, body: ByteArray) {
        out.write(ByteBuffer.allocate(4).putInt(8 + body.size).array())
        out.write(type.toByteArray(Charsets.ISO_8859_1))
        out.write(body)
    }

    private fun visitTables(data: ByteArray, from: Int, to: Int, each: (type: String, entries: Int, at: Int) -> Unit) {
        children(data, from, to) { type, start, size, header ->
            when (type) {
                in CONTAINERS -> visitTables(data, start + header, start + size, each)
                "stco", "co64" -> each(type, ByteBuffer.wrap(data, start + header + 4, 4).int, start + header + 8)
            }
            true
        }
    }
}
