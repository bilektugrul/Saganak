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
import okhttp3.HttpUrl.Companion.toHttpUrl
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
 * Multi-connection downloader with dynamic splitting.
 *
 * - If the size is known and the server supports Range, the file is split into [DownloadSpec.connections] segments.
 * - A connection that finishes its segment splits the segment with the most work left in two and takes the second half
 *   (IDM style), so one slow connection doesn't hold up the whole download.
 * - Each segment's progress is reported via [onCheckpoint] only after it's `sync`ed to disk;
 *   even if the process dies suddenly, resuming from the saved position is safe.
 * - Without Range support one connection is used; on a disconnect it restarts from zero if [restartIfNotResumable] is on.
 */
class SegmentedDownloader(
    private val client: OkHttpClient,
    private val spec: DownloadSpec,
    initialSegments: List<SegmentState>,
    private val sink: RandomAccessSink,
    private val throttles: List<Throttle> = emptyList(),
    /** Suspends until the network is available. */
    private val networkGate: suspend () -> Unit = {},
    private val onCheckpoint: (List<SegmentState>) -> Unit = {},
    private val checkpointIntervalMs: Long = 2_000,
    private val restartIfNotResumable: Boolean = true,
    private val onEvent: (EngineEvent) -> Unit = {},
) : Downloader {
    private class Seg(start: Long, end: Long, pos: Long) {
        @Volatile var start: Long = start
        @Volatile var end: Long = end
        @Volatile var pos: Long = pos
        @Volatile var active = false
        @Volatile var connected = false
        /** The open response runs to the end of the file; if the segment's end grows, reading continues from the same stream. */
        @Volatile var streaming = false
        @Volatile var lastError: String? = null
        @Volatile var retryAt = 0L
        @Volatile var worker = -1
        /** This segment is downloaded with a plain request from the start of the file, without Range. */
        @Volatile var plain = false
        /** Speed measurement: this connection's first and last data time and the bytes received in between. */
        @Volatile var firstDataAt = 0L
        @Volatile var lastDataAt = 0L
        @Volatile var measured = 0L

        fun rate(): Long = if (lastDataAt > firstDataAt) measured * 1000 / (lastDataAt - firstDataAt) else 0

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
    /** The address is parsed once, not again for each segment request. */
    private val httpUrl by lazy { spec.url.toHttpUrl() }
    @Volatile private var refusedAny = false
    @Volatile private var reportedLimit = 0
    private val peakReceiving = AtomicInteger(0)
    /** Requests sent whose response headers haven't arrived yet. */
    private val inFlight = AtomicInteger(0)
    @Volatile private var retryAfterMs = 0L
    @Volatile private var lastDataAt = 0L

    /** The server throttles requests with Range; a plain request alone is faster, so only that one continues. */
    @Volatile private var rangePenalty = false
    /** In bounded-range mode, the slice asked per request; it shrinks while the server keeps sending a page. */
    @Volatile private var chunk = spec.boundedChunk
    private val chunkShrinks = AtomicInteger(0)
    @Volatile private var plainDecided = false
    @Volatile private var plainWorker = -1
    @Volatile private var plainStartedAt = 0L
    /** State of the plain stream when ranged connections start receiving data: the comparison is made over the same period. */
    @Volatile private var plainBaseAt = 0L
    @Volatile private var plainBaseBytes = 0L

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

    // --- Observation (UI) ---

    override val downloadedBytes: Long get() = downloaded.get()
    override val totalBytes: Long get() = knownTotal
    override val connectionCount: Int get() = activeConnections.get()
    fun segmentsSnapshot(): List<SegmentState> = segments.map { it.state() }
    override fun segmentInfos(): List<SegmentInfo> = segments.map { SegmentInfo(it.state(), it.active, it.connected, it.lastError, it.retryAt, it.worker) }

    /**
     * If the server refused extra connections, the number of connections receiving data at that moment (the server's limit); else 0.
     * Many file servers let one client open only a few connections at a time.
     */
    override val serverConnectionLimit: Int get() = if (refusedAny) peakReceiving.get() else 0
    override val rangeThrottled: Boolean get() = rangePenalty

    // --- Running ---

    /**
     * Runs the download until it completes. Returns the final segment states on success.
     * Throws [CancellationException] if cancelled, [DownloadError] on a permanent error.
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
                throw DownloadError.Unknown("The download is incomplete")
            }
            withContext(NonCancellable) {
                try {
                    sink.sync()
                } catch (e: IOException) {
                    throw DownloadError.Storage(e.message ?: "Could not write to disk", e)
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
                onEvent(EngineEvent.CheckpointFailed(e.message ?: e.javaClass.simpleName))
                return
            }
            segmentsSnapshot()
        }
        runCatching { onCheckpoint(snapshot) }
    }

    private fun nextWork(worker: Int): Seg? = synchronized(stateLock) {
        if (rangePenalty && worker != plainWorker) return null
        // The unowned segment closest to finishing first: half-done segments don't wait long.
        segments.filter { !it.active && !it.done }.minByOrNull { it.remaining }?.let {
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
            onEvent(EngineEvent.SegmentSplit(victim.start, fresh.start, fresh.end))
            fresh
        }
    }

    private fun reportLimit() {
        val limit = serverConnectionLimit
        if (limit > 0 && limit != reportedLimit) {
            reportedLimit = limit
            onEvent(EngineEvent.ServerLimit(limit))
        }
    }

    /** As many connections as the server allows are receiving data. */
    private fun limitFull(): Boolean {
        val receiving = activeConnections.get()
        return refusedAny && receiving > 0 && receiving >= serverConnectionLimit
    }

    private fun hasUnclaimedWork(): Boolean = synchronized(stateLock) {
        segments.any { !it.active && !it.done } ||
            (spec.canSegment && segments.any { it.active && !it.done && it.remaining >= 2 * spec.minSplitSize })
    }

    private suspend fun worker(index: Int) {
        var refusals = 0
        while (true) {
            val seg = nextWork(index) ?: return
            seg.worker = index
            val refused = try {
                downloadSegment(seg)
            } finally {
                seg.worker = -1
                seg.active = false
            }
            // A refused connection leaves its segment; a connection receiving data can take it over when it finishes.
            if (refused) {
                refusals++
                // A connection refused while the limit is full is surplus and closes; the connections receiving data take its work.
                // A refusal below the limit is mostly the server not yet releasing a finished request: retry after a short
                // while. If nobody is receiving data, wait as long as the server asks.
                if (limitFull() || (activeConnections.get() > 0 && refusals > LAG_RETRIES)) {
                    seg.lastError = null
                    absorbIdle()
                    return
                }
                val othersBusy = activeConnections.get() > 0 || inFlight.get() > 0
                val wait = if (othersBusy) LAG_RETRY_MS * refusals
                // If the server gave "Retry-After", follow it: frequent retries can bring a captcha or a ban.
                else (retryAfterMs.takeIf { it > 0 } ?: min(15_000L, 2_000L * refusals)).coerceAtMost(MAX_RETRY_AFTER_MS)
                val until = System.currentTimeMillis() + wait
                seg.retryAt = until
                onEvent(EngineEvent.ConnectionRefused(seg.start, seg.lastError.orEmpty(), activeConnections.get(), wait))
                // If the working connections finish all remaining work during the wait, the download completes without waiting.
                while (hasUnclaimedWork()) {
                    if (limitFull()) {
                        seg.lastError = null
                        seg.retryAt = 0
                        absorbIdle()
                        return
                    }
                    val left = until - System.currentTimeMillis()
                    if (left <= 0) break
                    delay(min(1_000L, left))
                }
            } else {
                refusals = 0
            }
        }
    }

    /**
     * A 401/403/423/429/503 arriving while other connections receive data, wait for a response or just received data
     * means the server's concurrent connection limit. If no data has come for a long time, the same response is a real
     * error (e.g. an expired link) and the download stops.
     */
    private fun isConnectionRefusal(e: DownloadError): Boolean {
        val othersBusy = activeConnections.get() > 0 || inFlight.get() > 0
        val recentData = lastDataAt > 0 && System.currentTimeMillis() - lastDataAt < REFUSAL_GRACE_MS
        if (!othersBusy && !recentData) return false
        return (e is DownloadError.Http && e.code in REFUSAL_CODES) ||
            (e is DownloadError.Network && e.httpCode in REFUSAL_CODES)
    }

    /** @return true if the server refused the connection (segment not finished), false if the segment finished. */
    private suspend fun downloadSegment(seg: Seg): Boolean {
        var attempts = 0
        while (!seg.done) {
            currentCoroutineContext().ensureActive()
            networkGate()
            val before = seg.pos
            val shrinks = chunkShrinks.get()
            val error: Throwable = try {
                val finished = streamRange(seg)
                if (finished || seg.done) return false
                // The slice asked with a bounded range finished or was shrunk; the next slice is requested.
                if (spec.boundedChunk > 0 && (seg.pos > before || chunkShrinks.get() != shrinks)) continue
                IOException("The server closed the connection early")
            } catch (e: CancellationException) {
                throw e
            } catch (e: DownloadError) {
                if (isConnectionRefusal(e)) {
                    seg.lastError = e.message
                    refusedAny = true
                    reportLimit()
                    return true
                }
                if (!e.retryable) {
                    failed = e is DownloadError.Storage || failed
                    throw e
                }
                e
            } catch (e: IOException) {
                e
            }
            currentCoroutineContext().ensureActive()
            seg.lastError = error.message
            if (seg.pos > before) attempts = 0 else attempts++
            onEvent(EngineEvent.SegmentRetry(seg.start, error.message ?: error.javaClass.simpleName, attempts, spec.maxRetries))
            if (attempts > spec.maxRetries) {
                throw (error as? DownloadError) ?: DownloadError.Network(error.message ?: "Network error", error)
            }
            // Can't resume without Range support
            if (!spec.canSegment && spec.resumeSupport == ResumeSupport.NOT_SUPPORTED && seg.pos > 0) {
                if (!restartIfNotResumable) {
                    throw DownloadError.ResumeUnsupported("The server doesn't support resuming; the connection dropped")
                }
                onEvent(EngineEvent.RestartingFromZero)
                resetToStart(seg)
            }
            delay(backoffMs(attempts))
        }
        return false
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
     * Downloads the rest of the segment with a single HTTP request.
     * @return true if the segment finished, false if the stream ended early.
     */
    private suspend fun streamRange(seg: Seg): Boolean {
        val from = seg.pos
        val to = seg.end
        val builder = Http.requestBuilder(httpUrl, spec.options)
        // The first request from the start sends no Range: some servers throttle ranged requests (download managers) and
        // send a plain request at the speed they give browsers. The response runs to the end of the file, so on normal
        // servers too the connection only reads its own share and lets go.
        val bounded = spec.boundedChunk > 0 && spec.canSegment
        val plain = !bounded && spec.canSegment && from == 0L && seg.start == 0L && !rangePenalty
        seg.plain = plain
        if (plain) plainWorker = seg.worker
        val sendRange = (spec.canSegment || from > 0) && !plain
        // Open-ended range: a connection that finishes its segment can read the work behind it from the same response.
        // Some servers answer an open-ended range from the start like the whole file (200), so the first segment is asked closed.
        val openEnded = !bounded && spec.canSegment && from > 0
        if (sendRange) {
            val last = if (bounded) min(to, from + chunk - 1) else to
            builder.header("Range", if (last >= 0 && !openEnded) "bytes=$from-$last" else "bytes=$from-")
            val validator = spec.etag?.takeIf { Http.isStrongEtag(it) } ?: spec.lastModified
            if (validator != null) builder.header("If-Range", validator)
        }
        val call = client.newCall(builder.get().build())
        inFlight.incrementAndGet()
        val response: Response = try {
            call.await()
        } catch (e: IOException) {
            throw DownloadError.Network(e.message ?: "Connection error", e)
        } finally {
            inFlight.decrementAndGet()
        }
        return coroutineScope {
            // When the blocking read is cancelled, close the call to end the read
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
        /** The response runs to the end of the file; when the segment finishes, the work behind it can be read from the same response. */
        var toEnd = false
        when {
            code == 206 -> {
                val range = Http.parseContentRange(resp.header("Content-Range"))
                if (range == null || range.first != from) {
                    throw DownloadError.ResumeUnsupported("The server returned a wrong range: ${resp.header("Content-Range")}")
                }
                if (spec.totalLength > 0 && range.third > 0 && range.third != spec.totalLength) {
                    throw DownloadError.FileChanged("The file's size on the server changed (${spec.totalLength} → ${range.third})")
                }
                toEnd = knownTotal > 0 && range.second == knownTotal - 1
            }
            code == 200 && spec.boundedChunk > 0 && resp.header("Content-Type")?.contains("html", true) == true -> {
                // The server sent a page again instead of a slice this size: the slice is shrunk and asked again.
                val asked = Regex("bytes=(\\d+)-(\\d+)").find(resp.request.header("Range").orEmpty())
                    ?.let { it.groupValues[2].toLong() - it.groupValues[1].toLong() + 1 } ?: chunk
                val shrunk = synchronized(stateLock) {
                    // If another connection already shrank the slice, just ask again with the new size.
                    val smaller = when {
                        asked > chunk -> false
                        asked <= MIN_BOUNDED_CHUNK -> throw DownloadError.Network("The server sent a page instead of the file")
                        else -> { chunk = maxOf(MIN_BOUNDED_CHUNK, asked / 2); true }
                    }
                    chunkShrinks.incrementAndGet()
                    smaller
                }
                if (shrunk) onEvent(EngineEvent.ChunkShrunk(chunk))
                return false
            }
            code == 200 -> {
                if (sentRange) {
                    if (spec.canSegment && segments.size > 1) {
                        // If-Range didn't match or the server no longer supports ranges
                        throw if (spec.etag != null || spec.lastModified != null)
                            DownloadError.FileChanged("The file on the server changed; it must be downloaded again from the start")
                        else DownloadError.ResumeUnsupported("The server no longer supports resuming")
                    }
                    // Single segment: the whole body comes from the start, write from the start
                    if (seg.pos > seg.start) resetToStart(seg)
                }
                val len = resp.body.contentLength()
                if (spec.totalLength > 0 && len > 0 && len != spec.totalLength) {
                    throw DownloadError.FileChanged("The file's size on the server changed")
                }
                toEnd = knownTotal > 0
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
                throw DownloadError.Http(code, "HTTP 416 Range not satisfiable")
            }
            code >= 400 && Http.isChallenge(resp) -> throw DownloadError.Challenge(code, "HTTP $code: Cloudflare bot check")
            code == 408 || code == 425 || code == 429 || code in 500..599 -> {
                val wait = Http.retryAfterMs(resp.header("Retry-After"))
                wait?.let { retryAfterMs = it }
                throw DownloadError.Network(Http.describe(resp), httpCode = code, retryAfterMs = wait ?: 0)
            }
            code >= 400 -> throw DownloadError.Http(code, Http.describe(resp))
            else -> throw DownloadError.Unknown("Unexpected response: HTTP $code")
        }

        val source = resp.body.source()
        val buf = ByteArray(spec.bufferSize)
        seg.lastError = null
        seg.retryAt = 0
        seg.connected = true
        seg.streaming = toEnd
        val receiving = activeConnections.incrementAndGet()
        peakReceiving.accumulateAndGet(receiving) { a, b -> maxOf(a, b) }
        onEvent(EngineEvent.ConnectionOpened(seg.start, resp.code))
        if (refusedAny) reportLimit()
        absorbIdle()
        try {
            while (true) {
                currentCoroutineContext().ensureActive()
                // If the plain stream is faster, ranged connections are dropped; the plain stream takes over their segments.
                if (rangePenalty && !seg.plain) return true
                val want = if (seg.end < 0) buf.size else min(buf.size.toLong(), seg.end - seg.pos + 1).toInt()
                if (want <= 0) {
                    if (seg.plain && !plainDecided) decidePlain(force = true)
                    // The segment may have grown from elsewhere meanwhile.
                    if (toEnd && (absorbWaiting(seg) || synchronized(seg) { !seg.done })) continue
                    return true
                }
                val n = try {
                    source.read(buf, 0, want)
                } catch (e: IOException) {
                    currentCoroutineContext().ensureActive()
                    throw DownloadError.Network(e.message ?: "Read error", e)
                }
                if (n == -1) {
                    if (seg.end < 0) {
                        // A stream of unknown size ended
                        synchronized(seg) { seg.end = seg.pos - 1 }
                        knownTotal = seg.pos
                        return true
                    }
                    return seg.done
                }
                var off = 0
                while (off < n) {
                    val written = writeChunk(seg, buf, off, n - off)
                    for (t in throttles) t.acquire(written)
                    off += written
                    // The segment was split or finished; if what follows can't be taken over, our share is done.
                    if (off < n && !(toEnd && absorbWaiting(seg))) return true
                }
            }
        } finally {
            seg.connected = false
            seg.streaming = false
            activeConnections.decrementAndGet()
        }
    }

    /**
     * If the server imposed a connection limit, a connection that finishes its segment takes over the untouched unowned
     * segment right behind it without opening a new request: limited connections download their shares in one stream.
     */
    private fun absorbNext(seg: Seg): Boolean = synchronized(stateLock) {
        val plainMode = rangePenalty && seg.plain
        if (!refusedAny && !plainMode) return false
        // The plain stream takes over the segment behind it, together with what a ranged connection downloaded: skipping
        // isn't possible in a stream, so those bytes are read again and written to the same place.
        val next = segments.firstOrNull {
            !it.active && it.start == seg.end + 1 && (plainMode || (!it.done && it.pos == it.start))
        } ?: return false
        if (next.pos > next.start) downloaded.addAndGet(-(next.pos - next.start))
        synchronized(seg) { seg.end = next.end }
        segments.remove(next)
        true
    }

    /**
     * When the server's connection limit is full, unowned segments don't wait their turn: they join the share of the
     * connection right before them that reads to the end of the file. So each connection's range for one request is known up front.
     */
    private fun absorbIdle() {
        synchronized(stateLock) {
            if (!limitFull()) return
            for (seg in segments.filter { it.active && it.streaming && !it.done }) {
                while (absorbNext(seg)) { }
            }
        }
    }

    /** In a plain stream, wait briefly while the connection of the segment behind closes; otherwise a new request would be needed. */
    private suspend fun absorbWaiting(seg: Seg): Boolean {
        repeat(30) {
            if (absorbNext(seg)) return true
            val waiting = rangePenalty && seg.plain && segments.any { it.active && it.start == seg.end + 1 }
            if (!waiting) return false
            delay(100)
        }
        return false
    }

    /**
     * On a normal server the plain stream and ranged connections run at roughly the same speed. If the plain stream is
     * clearly faster per connection than the ranged ones, the server throttles ranged requests: the other connections are
     * dropped and the rest of the file is read from the plain stream. Such servers also share the total speed among
     * connections, so the plain stream gets even faster when alone.
     */
    private fun decidePlain(force: Boolean) {
        val now = System.currentTimeMillis()
        val plainMs = (now - plainStartedAt).coerceAtLeast(1)
        val enough = plainMs >= PLAIN_MIN_SAMPLE_MS || (segments.firstOrNull { it.plain }?.measured ?: 0) >= PLAIN_MIN_SAMPLE_BYTES
        if (plainStartedAt == 0L || (!force && plainMs < PLAIN_TRIAL_MS) || !enough) {
            if (force) plainDecided = true
            return
        }
        plainDecided = true
        if (segments.size < 2) return
        val plainSeg = segments.firstOrNull { it.plain } ?: return
        val since = if (plainBaseAt > 0) plainBaseAt else plainSeg.firstDataAt
        val plainMsInWindow = plainSeg.lastDataAt - since
        if (plainMsInWindow <= 0) return
        val plainRate = (plainSeg.measured - plainBaseBytes) * 1000 / plainMsInWindow
        // The average of each ranged connection's own speed; no decision without enough data to measure.
        val rates = segments.filter { !it.plain && it.lastDataAt - it.firstDataAt >= PLAIN_RATE_MIN_MS }.map { it.rate() }
        if (rates.isEmpty()) return
        val rangedRate = rates.sum() / rates.size
        if (plainRate > rangedRate * PLAIN_FACTOR) {
            rangePenalty = true
            onEvent(EngineEvent.RangeThrottled(plainRate, rangedRate))
        }
    }

    private fun writeChunk(seg: Seg, buf: ByteArray, off: Int, n: Int): Int = ioLock.read {
        val position: Long
        val len: Int
        synchronized(seg) {
            len = if (seg.end < 0) n else min(n.toLong(), seg.end - seg.pos + 1).toInt()
            if (len <= 0) return 0
            position = seg.pos
            seg.pos += len
        }
        try {
            sink.write(position, ByteBuffer.wrap(buf, off, len))
        } catch (e: IOException) {
            failed = true
            throw DownloadError.Storage(e.message ?: "Could not write to disk", e)
        }
        downloaded.addAndGet(len.toLong())
        val now = System.currentTimeMillis()
        lastDataAt = now
        if (!plainDecided) {
            if (seg.firstDataAt == 0L) seg.firstDataAt = now
            seg.lastDataAt = now
            seg.measured += len
            if (seg.plain) {
                if (plainStartedAt == 0L) plainStartedAt = now
                if (now - plainStartedAt >= PLAIN_TRIAL_MS) decidePlain(force = false)
            } else if (plainBaseAt == 0L) {
                segments.firstOrNull { it.plain }?.let { p ->
                    plainBaseAt = now
                    plainBaseBytes = p.measured
                }
            }
        }
        len
    }

    private companion object {
        const val MIN_BOUNDED_CHUNK = 1L shl 20
        val REFUSAL_CODES = setOf(401, 403, 423, 429, 503)
        const val MAX_RETRY_AFTER_MS = 3_600_000L
        const val REFUSAL_GRACE_MS = 90_000L
        const val LAG_RETRY_MS = 3_000L
        const val LAG_RETRIES = 4
        const val PLAIN_TRIAL_MS = 4_000L
        const val PLAIN_MIN_SAMPLE_MS = 200L
        const val PLAIN_MIN_SAMPLE_BYTES = 512 * 1024L
        const val PLAIN_RATE_MIN_MS = 100L
        const val PLAIN_FACTOR = 2.0
    }
}
