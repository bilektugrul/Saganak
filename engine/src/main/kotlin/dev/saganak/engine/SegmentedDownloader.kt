package dev.saganak.engine

import dev.saganak.engine.Http.await
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Response
import java.io.IOException
import java.nio.ByteBuffer
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.write
import kotlin.math.min

/**
 * Çok bağlantılı, dinamik bölmeli indirici.
 *
 * - Boyut biliniyor ve sunucu Range destekliyorsa dosya [DownloadSpec.connections] parçaya bölünür.
 * - Parçasını bitiren bağlantı, en çok işi kalan parçayı ikiye bölüp ikinci yarısını devralır (IDM tarzı),
 *   böylece yavaş bir bağlantı tüm indirmeyi bekletmez.
 * - Her parçanın ilerlemesi yalnızca diske `sync` edildikten sonra [onCheckpoint] ile bildirilir;
 *   süreç aniden ölse bile kaydedilen konumdan güvenle devam edilir.
 * - Range desteklenmiyorsa tek bağlantı kullanılır; kopmada [restartIfNotResumable] açıksa baştan başlanır.
 */
class SegmentedDownloader(
    private val client: OkHttpClient,
    private val spec: DownloadSpec,
    initialSegments: List<SegmentState>,
    private val sink: RandomAccessSink,
    private val throttles: List<Throttle> = emptyList(),
    /** Ağ yoksa ağ gelene kadar askıda kalır. */
    private val networkGate: suspend () -> Unit = {},
    private val onCheckpoint: (List<SegmentState>) -> Unit = {},
    private val checkpointIntervalMs: Long = 2_000,
    private val restartIfNotResumable: Boolean = true,
    private val log: (String) -> Unit = {},
) {
    private class Seg(start: Long, end: Long, pos: Long) {
        @Volatile var start: Long = start
        @Volatile var end: Long = end
        @Volatile var pos: Long = pos
        @Volatile var active = false
        @Volatile var connected = false

        val done: Boolean get() = end >= 0 && pos > end
        val remaining: Long get() = if (end < 0) Long.MAX_VALUE else end - pos + 1
        fun state() = SegmentState(start, end, pos)
    }

    private val segments = CopyOnWriteArrayList<Seg>()
    private val stateLock = Any()
    private val ioLock = ReentrantReadWriteLock()
    private val downloaded = AtomicLong(0)
    private val activeConnections = AtomicInteger(0)

    @Volatile private var failed = false
    @Volatile private var knownTotal: Long = spec.totalLength

    init {
        val usable = initialSegments.filter { it.start >= 0 && it.position >= it.start }
        if (usable.isNotEmpty() && spec.canSegment) {
            usable.forEach { segments += Seg(it.start, it.end, it.position) }
        } else if (usable.isNotEmpty() && usable.size == 1 && spec.resumeSupport != ResumeSupport.NOT_SUPPORTED) {
            val s = usable[0]
            segments += Seg(0, if (spec.totalLength > 0) spec.totalLength - 1 else -1, s.position)
        } else {
            createFreshSegments()
        }
        downloaded.set(segments.sumOf { it.pos - it.start })
    }

    private fun createFreshSegments() {
        segments.clear()
        val total = spec.totalLength
        if (!spec.canSegment) {
            segments += Seg(0, if (total > 0) total - 1 else -1, 0)
            return
        }
        val byMin = (total / spec.minSplitSize).coerceAtLeast(1)
        val count = min(spec.connections.toLong().coerceAtLeast(1), byMin).toInt()
        val size = total / count
        var start = 0L
        for (i in 0 until count) {
            val end = if (i == count - 1) total - 1 else start + size - 1
            segments += Seg(start, end, start)
            start = end + 1
        }
    }

    // --- Gözlem (UI) ---

    val downloadedBytes: Long get() = downloaded.get()
    val totalBytes: Long get() = knownTotal
    val connectionCount: Int get() = activeConnections.get()
    fun segmentsSnapshot(): List<SegmentState> = segments.map { it.state() }
    fun segmentInfos(): List<SegmentInfo> = segments.map { SegmentInfo(it.state(), it.active, it.connected) }

    // --- Çalıştırma ---

    /**
     * İndirmeyi tamamlanana kadar çalıştırır. Başarıda son parça durumlarını döndürür.
     * İptal edilirse [CancellationException], kalıcı hatada [DownloadError] fırlatır.
     */
    suspend fun run(): List<SegmentState> = withContext(Dispatchers.IO) {
        try {
            coroutineScope {
                val checkpointer = launch {
                    while (isActive) {
                        delay(checkpointIntervalMs)
                        checkpoint()
                    }
                }
                coroutineScope {
                    val workerCount = if (spec.canSegment) spec.connections.coerceIn(1, 64) else 1
                    repeat(workerCount) { idx ->
                        launch { worker(idx) }
                    }
                }
                checkpointer.cancel()
            }
            if (segments.any { !it.done }) {
                throw DownloadError.Unknown("İndirme eksik kaldı")
            }
            withContext(NonCancellable) {
                try {
                    sink.sync()
                } catch (e: IOException) {
                    throw DownloadError.Storage(e.message ?: "Diske yazılamadı", e)
                }
                val result = segmentsSnapshot()
                onCheckpoint(result)
                result
            }
        } catch (e: Throwable) {
            withContext(NonCancellable) { if (!failed) checkpoint() }
            throw e
        }
    }

    private fun checkpoint() {
        if (failed) return
        val snapshot = ioLock.write {
            try {
                sink.sync()
            } catch (e: IOException) {
                log("sync hatası: ${e.message}")
                return
            }
            segmentsSnapshot()
        }
        runCatching { onCheckpoint(snapshot) }
    }

    private fun nextWork(): Seg? = synchronized(stateLock) {
        segments.firstOrNull { !it.active && !it.done }?.let {
            it.active = true
            return it
        }
        if (!spec.canSegment) return null
        val victim = segments.filter { it.active && !it.done }.maxByOrNull { it.remaining } ?: return null
        synchronized(victim) {
            val rem = victim.remaining
            if (rem < 2 * spec.minSplitSize) return null
            val mid = victim.pos + rem / 2
            val fresh = Seg(mid, victim.end, mid).also { it.active = true }
            victim.end = mid - 1
            segments += fresh
            log("bölündü: [${victim.start}-${victim.end}] + [${fresh.start}-${fresh.end}]")
            fresh
        }
    }

    private suspend fun worker(index: Int) {
        while (true) {
            val seg = nextWork() ?: return
            try {
                downloadSegment(seg)
            } finally {
                seg.active = false
            }
        }
    }

    private suspend fun downloadSegment(seg: Seg) {
        var attempts = 0
        while (!seg.done) {
            currentCoroutineContext().ensureActive()
            networkGate()
            val before = seg.pos
            val error: Throwable = try {
                val finished = streamRange(seg)
                if (finished || seg.done) return
                IOException("Sunucu bağlantıyı erken kapattı")
            } catch (e: CancellationException) {
                throw e
            } catch (e: DownloadError) {
                if (!e.retryable) {
                    failed = e is DownloadError.Storage || failed
                    throw e
                }
                e
            } catch (e: IOException) {
                e
            }
            currentCoroutineContext().ensureActive()
            if (seg.pos > before) attempts = 0 else attempts++
            log("parça hatası (${seg.start}): ${error.message}, deneme $attempts")
            if (attempts > spec.maxRetries) {
                throw (error as? DownloadError) ?: DownloadError.Network(error.message ?: "Ağ hatası", error)
            }
            // Range desteklenmiyorsa kaldığı yerden devam edilemez
            if (!spec.canSegment && spec.resumeSupport == ResumeSupport.NOT_SUPPORTED && seg.pos > 0) {
                if (!restartIfNotResumable) {
                    throw DownloadError.ResumeUnsupported("Sunucu devam ettirmeyi desteklemiyor; bağlantı koptu")
                }
                resetToStart(seg)
            }
            delay(backoffMs(attempts))
        }
    }

    private fun backoffMs(attempt: Int): Long = when {
        attempt <= 0 -> 300L
        else -> min(30_000L, 1_000L shl min(attempt - 1, 5))
    }

    private fun resetToStart(seg: Seg) {
        ioLock.write {
            synchronized(seg) {
                downloaded.addAndGet(-(seg.pos - seg.start))
                seg.pos = seg.start
            }
            runCatching { sink.truncate(0) }
        }
    }

    /**
     * Parçanın kalanını tek HTTP isteğiyle indirir.
     * @return parça bittiyse true, akış erken bittiyse false.
     */
    private suspend fun streamRange(seg: Seg): Boolean {
        val from = seg.pos
        val to = seg.end
        val builder = Http.requestBuilder(spec.url, spec.options)
        val sendRange = spec.canSegment || from > 0
        if (sendRange) {
            builder.header("Range", if (to >= 0) "bytes=$from-$to" else "bytes=$from-")
            val validator = spec.etag?.takeIf { Http.isStrongEtag(it) } ?: spec.lastModified
            if (validator != null) builder.header("If-Range", validator)
        }
        val call = client.newCall(builder.get().build())
        val response: Response = try {
            call.await()
        } catch (e: IOException) {
            throw DownloadError.Network(e.message ?: "Bağlantı hatası", e)
        }
        return coroutineScope {
            // Engelleyen okuma iptal edildiğinde çağrıyı kapatarak okumayı sonlandır
            val watcher = launch { try { awaitCancellation() } finally { call.cancel() } }
            try {
                response.use { handleResponse(seg, it, from, sendRange) }
            } finally {
                watcher.cancel()
            }
        }
    }

    private suspend fun handleResponse(seg: Seg, resp: Response, from: Long, sentRange: Boolean): Boolean {
        val code = resp.code
        when {
            code == 206 -> {
                val range = Http.parseContentRange(resp.header("Content-Range"))
                if (range == null || range.first != from) {
                    throw DownloadError.ResumeUnsupported("Sunucu hatalı aralık döndürdü: ${resp.header("Content-Range")}")
                }
                if (spec.totalLength > 0 && range.third > 0 && range.third != spec.totalLength) {
                    throw DownloadError.FileChanged("Sunucudaki dosyanın boyutu değişti (${spec.totalLength} → ${range.third})")
                }
            }
            code == 200 -> {
                if (sentRange) {
                    if (spec.canSegment && segments.size > 1) {
                        // If-Range uyuşmadı veya sunucu artık aralık desteklemiyor
                        throw if (spec.etag != null || spec.lastModified != null)
                            DownloadError.FileChanged("Sunucudaki dosya değişmiş; baştan indirilmesi gerekiyor")
                        else DownloadError.ResumeUnsupported("Sunucu artık kaldığı yerden devam etmeyi desteklemiyor")
                    }
                    // Tek parça: tüm gövde baştan geliyor, baştan yaz
                    if (seg.pos > seg.start) resetToStart(seg)
                }
                val len = resp.body.contentLength()
                if (spec.totalLength > 0 && len > 0 && len != spec.totalLength) {
                    throw DownloadError.FileChanged("Sunucudaki dosyanın boyutu değişti")
                }
                if (spec.totalLength <= 0 && len > 0) {
                    knownTotal = len
                    synchronized(seg) { seg.end = len - 1 }
                }
            }
            code == 416 -> {
                if (knownTotal > 0 && from >= knownTotal) {
                    synchronized(seg) { seg.end = seg.pos - 1 }
                    return true
                }
                throw DownloadError.Http(code, "HTTP 416 Aralık karşılanamıyor")
            }
            code == 408 || code == 425 || code == 429 || code in 500..599 ->
                throw DownloadError.Network("HTTP $code ${resp.message}".trim())
            code >= 400 -> throw DownloadError.Http(code, "HTTP $code ${resp.message}".trim())
            else -> throw DownloadError.Unknown("Beklenmeyen yanıt: HTTP $code")
        }

        val source = resp.body.source()
        val buf = ByteArray(spec.bufferSize)
        seg.connected = true
        activeConnections.incrementAndGet()
        try {
            while (true) {
                currentCoroutineContext().ensureActive()
                val want = if (seg.end < 0) buf.size else min(buf.size.toLong(), seg.end - seg.pos + 1).toInt()
                if (want <= 0) return true
                val n = try {
                    source.read(buf, 0, want)
                } catch (e: IOException) {
                    currentCoroutineContext().ensureActive()
                    throw DownloadError.Network(e.message ?: "Okuma hatası", e)
                }
                if (n == -1) {
                    if (seg.end < 0) {
                        // Boyutu bilinmeyen akış bitti
                        synchronized(seg) { seg.end = seg.pos - 1 }
                        knownTotal = seg.pos
                        return true
                    }
                    return seg.done
                }
                val written = writeChunk(seg, buf, n)
                for (t in throttles) t.acquire(written)
                if (written < n) return true // parça bölündü, payımıza düşen kısım bitti
            }
        } finally {
            seg.connected = false
            activeConnections.decrementAndGet()
        }
    }

    private fun writeChunk(seg: Seg, buf: ByteArray, n: Int): Int = ioLock.read {
        val position: Long
        val len: Int
        synchronized(seg) {
            len = if (seg.end < 0) n else min(n.toLong(), seg.end - seg.pos + 1).toInt()
            if (len <= 0) return 0
            position = seg.pos
            seg.pos += len
        }
        try {
            sink.write(position, ByteBuffer.wrap(buf, 0, len))
        } catch (e: IOException) {
            failed = true
            throw DownloadError.Storage(e.message ?: "Diske yazılamadı", e)
        }
        downloaded.addAndGet(len.toLong())
        len
    }
}
