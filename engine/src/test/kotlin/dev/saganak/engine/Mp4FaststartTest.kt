package dev.saganak.engine

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.ByteBuffer
import java.nio.file.Files

class Mp4FaststartTest {

    private val dir = Files.createTempDirectory("faststart").toFile()

    private fun box(type: String, vararg body: ByteArray): ByteArray {
        val inner = body.fold(ByteArray(0)) { a, b -> a + b }
        return ByteBuffer.allocate(4).putInt(8 + inner.size).array() + type.toByteArray() + inner
    }

    private fun stco(offsets: List<Long>): ByteArray {
        val bb = ByteBuffer.allocate(8 + offsets.size * 4).putInt(0).putInt(offsets.size)
        offsets.forEach { bb.putInt(it.toInt()) }
        return box("stco", bb.array())
    }

    /** ftyp, mdat with three chunks, then a moov whose two tracks point at the chunks. */
    private fun sample(): Pair<File, List<ByteArray>> {
        val ftyp = box("ftyp", "isom\u0000\u0000\u0002\u0000isom".toByteArray())
        val chunks = listOf(ByteArray(40) { 1 }, ByteArray(25) { 2 }, ByteArray(60) { 3 })
        val mdat = box("mdat", *chunks.toTypedArray())
        val base = ftyp.size + 8L
        val offsets = listOf(base, base + 40, base + 65)
        fun trak(o: List<Long>) = box("trak", box("tkhd", ByteArray(12)), box("mdia", box("minf", box("stbl", box("stsd", ByteArray(8)), stco(o)))))
        val moov = box("moov", box("mvhd", ByteArray(20)), trak(offsets.take(2)), trak(offsets.drop(2)))
        val f = File(dir, "in.mp4")
        f.writeBytes(ftyp + mdat + moov)
        return f to chunks
    }

    private class Parsed(val order: List<String>, val chunks: List<Pair<String, List<Long>>>)

    private fun parse(data: ByteArray): Parsed {
        val order = ArrayList<String>()
        val tables = ArrayList<Pair<String, List<Long>>>()
        fun walk(from: Int, to: Int, top: Boolean) {
            var pos = from
            while (pos + 8 <= to) {
                val size = ByteBuffer.wrap(data, pos, 4).int
                val type = String(data, pos + 4, 4)
                if (top) order += type
                when (type) {
                    "moov", "trak", "mdia", "minf", "stbl" -> walk(pos + 8, pos + size, false)
                    "stco", "co64" -> {
                        val n = ByteBuffer.wrap(data, pos + 12, 4).int
                        tables += type to (0 until n).map {
                            if (type == "stco") ByteBuffer.wrap(data, pos + 16 + it * 4, 4).int.toLong() and 0xFFFFFFFFL
                            else ByteBuffer.wrap(data, pos + 16 + it * 8, 8).long
                        }
                    }
                }
                pos += size
            }
        }
        walk(0, data.size, true)
        return Parsed(order, tables)
    }

    private fun assertChunks(out: ByteArray, parsed: Parsed, chunks: List<ByteArray>) {
        val offsets = parsed.chunks.flatMap { it.second }
        offsets.zip(chunks).forEach { (o, c) -> assertArrayEquals(c, out.copyOfRange(o.toInt(), o.toInt() + c.size)) }
    }

    @Test fun movesMoovInFrontAndShiftsOffsets() {
        val (input, chunks) = sample()
        val output = File(dir, "out.mp4")
        var last = 0L
        assertTrue(Mp4Faststart.rewrite(input, output, { last = it }))
        val out = output.readBytes()
        val parsed = parse(out)
        assertEquals(listOf("ftyp", "moov", "mdat"), parsed.order)
        assertEquals(listOf("stco", "stco"), parsed.chunks.map { it.first })
        assertChunks(out, parsed, chunks)
        assertEquals(input.length(), out.size.toLong())
        assertEquals(out.size.toLong(), last)
    }

    @Test fun switchesToLongOffsetsWhenShortOnesOverflow() {
        val (input, chunks) = sample()
        val output = File(dir, "out64.mp4")
        assertTrue(Mp4Faststart.rewrite(input, output, limit32 = 200))
        val out = output.readBytes()
        val parsed = parse(out)
        assertEquals(listOf("ftyp", "moov", "mdat"), parsed.order)
        assertEquals(listOf("co64", "co64"), parsed.chunks.map { it.first })
        assertChunks(out, parsed, chunks)
        assertEquals(input.length() + 3 * 4, out.size.toLong())
    }

    @Test fun leavesFilesThatAlreadyStartWithMoov() {
        val (input, _) = sample()
        val output = File(dir, "again.mp4")
        assertTrue(Mp4Faststart.rewrite(input, output))
        val second = File(dir, "second.mp4")
        assertFalse(Mp4Faststart.rewrite(output, second))
        assertFalse(second.exists())
    }
}
