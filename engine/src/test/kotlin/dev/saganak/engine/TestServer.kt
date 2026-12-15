package dev.saganak.engine

import java.io.BufferedInputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** Testler için Range destekli, hata enjekte edilebilen minimal HTTP/1.1 sunucusu. */
class TestServer(
    @Volatile var data: ByteArray,
    @Volatile var supportRange: Boolean = true,
    @Volatile var etag: String? = "\"v1\"",
    @Volatile var contentDisposition: String? = null,
    @Volatile var contentType: String = "application/octet-stream",
    /** İlk N yanıtta bu kadar bayttan sonra bağlantıyı kopar. */
    @Volatile var cutAfterBytes: Int = -1,
    @Volatile var cutResponses: Int = 0,
    /** Her 16 KB'lık yazımdan sonra bekleme (ms). */
    @Volatile var chunkDelayMs: Long = 0,
    @Volatile var status: Int = 0,
    @Volatile var sendLength: Boolean = true,
    /** Aralık destekli olduğu halde `bytes=0-` isteğini yok sayıp `Accept-Ranges: none` gönderir. */
    @Volatile var misreportRanges: Boolean = false,
    /** Aynı anda bundan fazla istek gelirse fazlası [limitStatus] ile reddedilir (0 = sınırsız). */
    @Volatile var maxConcurrent: Int = 0,
    @Volatile var limitStatus: Int = 429,
    /** Reddedilen isteklere gönderilen Retry-After (saniye, 0 = gönderilmez). */
    @Volatile var limitRetryAfterSec: Int = 0,
    /** Reddedilen istekler [limitStatus] döndüren bu sayfaya yönlendirilir (myabandonware'in /423 sayfası gibi). */
    @Volatile var limitRedirect: String? = null,
    /** Range içeren yanıtlarda her 16 KB'tan sonra beklenen süre; aralıklı istekleri kısan sunucuları taklit eder. */
    @Volatile var rangedChunkDelayMs: Long = 0,
    /** Doluysa bu çerezi göndermeyen istekler Cloudflare doğrulama sayfasıyla (403) karşılanır. */
    @Volatile var clearanceCookie: String? = null,
    /** Tarayıcı kimliğiyle gelen istekler yanıtsız kapatılır. */
    @Volatile var dropBrowserAgents: Boolean = false,
    /** Sonuna kadar ya da aralıksız istenince sayfa verilir; yalnızca en fazla bu boyda sınırlı aralıklar sunulur. */
    @Volatile var boundedOnly: Long = 0,
) : AutoCloseable {
    private val server = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
    val requests = CopyOnWriteArrayList<Map<String, String>>()
    val rangeRequests = AtomicInteger()
    private val cuts = AtomicInteger()
    private val active = AtomicInteger()
    /** Sınır yüzünden reddedilen istekler. */
    val refusedCount = AtomicInteger()
    /** Aynı anda sunulan en fazla yanıt. */
    val peakConcurrent = AtomicInteger()
    val activeCount: Int get() = active.get()
    @Volatile private var running = true

    val url: String get() = "http://127.0.0.1:${server.localPort}/files/test%20file.bin"

    init {
        thread(isDaemon = true) {
            while (running) {
                val s = try { server.accept() } catch (e: Exception) { break }
                thread(isDaemon = true) {
                    val now = active.incrementAndGet()
                    val refuse = maxConcurrent in 1 until now
                    if (!refuse) peakConcurrent.accumulateAndGet(now) { a, b -> maxOf(a, b) }
                    try {
                        runCatching { handle(s, refuse) }
                    } finally {
                        active.decrementAndGet()
                        runCatching { s.close() }
                    }
                }
            }
        }
    }

    private fun handle(s: Socket, refuse: Boolean) {
        val input = BufferedInputStream(s.getInputStream())
        val lines = ArrayList<String>()
        val sb = StringBuilder()
        while (true) {
            val c = input.read()
            if (c < 0) return
            if (c == '\n'.code) {
                val line = sb.toString().trimEnd('\r'); sb.clear()
                if (line.isEmpty()) break
                lines += line
            } else sb.append(c.toChar())
        }
        val headers = lines.drop(1).associate { it.substringBefore(':').trim().lowercase() to it.substringAfter(':').trim() }
        requests += headers + ("_line" to lines.first())
        val out = s.getOutputStream()
        val body = data
        val path = lines.first().split(' ').getOrNull(1).orEmpty()
        if (dropBrowserAgents && headers["user-agent"].orEmpty().startsWith("Mozilla/")) return
        limitRedirect?.let { page ->
            if (path == page) {
                val html = "<html>Locked</html>".toByteArray()
                write(out, "HTTP/1.1 $limitStatus Locked\r\nContent-Type: text/html\r\nContent-Length: ${html.size}\r\nConnection: close\r\n\r\n".toByteArray() + html); return
            }
            if (refuse) {
                refusedCount.incrementAndGet()
                write(out, "HTTP/1.1 307 Temporary Redirect\r\nLocation: $page\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()); return
            }
        }
        if (refuse) {
            refusedCount.incrementAndGet()
            val retry = if (limitRetryAfterSec > 0) "Retry-After: $limitRetryAfterSec\r\n" else ""
            write(out, "HTTP/1.1 $limitStatus Too Many\r\n${retry}Content-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()); return
        }
        clearanceCookie?.let { need ->
            if (headers["cookie"].orEmpty().split(';').none { it.trim() == need }) {
                val page = "<html><title>Just a moment...</title><script src=\"/cdn-cgi/challenge-platform/x\"></script></html>".toByteArray()
                val head = listOf(
                    "HTTP/1.1 403 Forbidden", "Server: cloudflare", "cf-mitigated: challenge", "Content-Type: text/html",
                    "Content-Length: ${page.size}", "Connection: close", "", "",
                ).joinToString("\r\n")
                write(out, head.toByteArray() + page)
                return
            }
        }
        if (status != 0) {
            write(out, "HTTP/1.1 $status Err\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()); return
        }
        val range = headers["range"]
        val ifRange = headers["if-range"]
        if (boundedOnly > 0) {
            val m = range?.let { Regex("bytes=(\\d+)-(\\d+)").find(it) }
            if (m == null || m.groupValues[2].toLong() - m.groupValues[1].toLong() + 1 > boundedOnly) {
                val page = "<html><title>Quota exceeded</title></html>".toByteArray()
                write(out, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: ${page.size}\r\nConnection: close\r\n\r\n".toByteArray() + page)
                return
            }
        }
        var from = 0L
        var to = body.size - 1L
        var partial = false
        val ignored = misreportRanges && range != null && range.trim() == "bytes=0-"
        if (range != null && supportRange && !ignored && (ifRange == null || ifRange == etag)) {
            rangeRequests.incrementAndGet()
            val m = Regex("bytes=(\\d+)-(\\d*)").find(range)!!
            from = m.groupValues[1].toLong()
            to = m.groupValues[2].toLongOrNull()?.coerceAtMost(body.size - 1L) ?: (body.size - 1L)
            if (from >= body.size) {
                write(out, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */${body.size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()); return
            }
            partial = true
        }
        val h = StringBuilder()
        h.append(if (partial) "HTTP/1.1 206 Partial Content\r\n" else "HTTP/1.1 200 OK\r\n")
        h.append("Content-Type: $contentType\r\n")
        if (sendLength) h.append("Content-Length: ${to - from + 1}\r\n")
        if (partial) h.append("Content-Range: bytes $from-$to/${body.size}\r\n")
        if (misreportRanges) h.append("Accept-Ranges: none\r\n") else if (supportRange) h.append("Accept-Ranges: bytes\r\n")
        etag?.let { h.append("ETag: $it\r\n") }
        contentDisposition?.let { h.append("Content-Disposition: $it\r\n") }
        h.append("Connection: close\r\n\r\n")
        out.write(h.toString().toByteArray())
        val cut = if (cutAfterBytes >= 0 && cuts.incrementAndGet() <= cutResponses) cutAfterBytes else -1
        var pos = from
        var sent = 0
        while (pos <= to) {
            val n = minOf(16 * 1024L, to - pos + 1).toInt()
            val len = if (cut >= 0) minOf(n, cut - sent) else n
            if (len <= 0) { out.flush(); s.close(); return }
            out.write(body, pos.toInt(), len)
            pos += len; sent += len
            val delay = if (partial && rangedChunkDelayMs > 0) rangedChunkDelayMs else chunkDelayMs
            if (delay > 0) { out.flush(); Thread.sleep(delay) }
        }
        out.flush()
    }

    private fun write(out: OutputStream, b: ByteArray) { out.write(b); out.flush() }

    override fun close() { running = false; server.close() }
}
