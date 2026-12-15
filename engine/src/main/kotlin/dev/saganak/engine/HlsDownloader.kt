package dev.saganak.engine

import dev.saganak.engine.Http.await
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.file.Files
import java.util.Collections
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicLongArray
import java.util.concurrent.atomic.AtomicReference
import java.util.concurrent.atomic.AtomicReferenceArray
import javax.crypto.Cipher
import javax.crypto.spec.IvParameterSpec
import javax.crypto.spec.SecretKeySpec

/** The shared state a download shows to the UI and the controller. */
interface Downloader {
    val downloadedBytes: Long
    /** Known or estimated total; -1 if unknown. */
    val totalBytes: Long
    val connectionCount: Int
    val serverConnectionLimit: Int
    /** The server throttles ranged requests, so the rest of the file comes from a single plain stream. */
    val rangeThrottled: Boolean get() = false
    fun segmentInfos(): List<SegmentInfo>
}

/**
 * A shared gate for the server's request limit (HTTP 429/503). The limit counts requests, so the main setting is the
 * shortest time between requests: when the limit is hit, this time drops to half the rate at that moment (an eighth on
 * servers that impose long bans) and the connection count halves; no request is sent until an ongoing ban ends.
 * Every [RECOVER_EVERY] successful requests add a connection, and on servers with short bans the gap shrinks by 10%.
 * Tracks and downloads from the same server share the same gate; the learned limit is stored via [onLearned] and given
 * to later downloads as [initial].
 */
class RateGate(
    private val maxConcurrent: Int,
    private val baseBackoffMs: Long = 10_000,
    initial: Limits? = null,
    private val minIntervalMs: Long = 20,
    private val onLearned: (Limits) -> Unit = {},
) {
    /**
     * [bannedUntil]: when the server's ban ends (epoch ms); it's honoured even after the app restarts.
     * [at]: when the limit was learned.
     */
    data class Limits(
        val concurrent: Int, val intervalMs: Long, val longBan: Boolean = false, val bannedUntil: Long = 0, val at: Long = 0,
    ) {
        fun encode() = "$concurrent:$intervalMs:${if (longBan) 1 else 0}:$bannedUntil:$at"

        /** Servers lift restrictions over time: the learned request gap halves for every hour since the limit. */
        fun aged(now: Long = System.currentTimeMillis()): Limits {
            val hours = (now - maxOf(at, bannedUntil)) / 3_600_000
            if (hours <= 0) return this
            val interval = intervalMs shr hours.coerceAtMost(62).toInt()
            return copy(intervalMs = if (interval < 20) 0 else interval)
        }

        companion object {
            fun decode(text: String?): Limits? {
                val p = text?.split(':') ?: return null
                if (p.size !in 2..5) return null
                return Limits(
                    p[0].toIntOrNull() ?: return null, p[1].toLongOrNull() ?: return null,
                    p.getOrNull(2) == "1", p.getOrNull(3)?.toLongOrNull() ?: 0, p.getOrNull(4)?.toLongOrNull() ?: 0,
                )
            }
        }
    }

    private val lock = Any()
    /** A server with an unknown limit starts with two connections, growing as segments arrive (a sudden burst of requests brings a ban). */
    private var allowed = (initial?.concurrent ?: SLOW_START).coerceIn(1, maxConcurrent.coerceAtLeast(1))
    private var everLimited = initial != null
    private var intervalMs = initial?.intervalMs ?: 0L
    private var longBan = initial?.longBan ?: false
    private var nextStart = 0L
    private var running = 0
    private var pauseUntil = initial?.bannedUntil ?: 0L
    private var banAnnounced = false
    private var strikes = 0
    private var successes = 0
    /** Requests sent since the last ban (or the start). */
    private var sinceBan = 0
    private val starts = ArrayDeque<Long>()

    val limit: Int get() = synchronized(lock) { allowed }
    val limited: Boolean get() = synchronized(lock) { intervalMs > 0 || allowed < maxConcurrent }
    val interval: Long get() = synchronized(lock) { intervalMs }

    /** Priorities (segment order) and counts of waiters; the smallest order goes first. */
    private val waiting = java.util.TreeMap<Long, Int>()

    /**
     * Takes a connection slot. The slot goes to the waiter with the smallest [priority]: segments are written to the file
     * in order, so a segment falling behind holds up the whole download.
     */
    suspend fun acquire(priority: Long = Long.MAX_VALUE) {
        synchronized(lock) { waiting.merge(priority, 1, Int::plus) }
        try {
            while (true) {
                val wait = synchronized(lock) {
                    val now = System.currentTimeMillis()
                    when {
                        now < pauseUntil -> pauseUntil - now
                        priority > waiting.firstKey() -> 20L
                        now < nextStart -> nextStart - now
                        running < allowed -> {
                            running++
                            sinceBan++
                            nextStart = now + intervalMs
                            starts.addLast(now)
                            while (starts.size > 20) starts.removeFirst()
                            0L
                        }
                        else -> 20L
                    }
                }
                if (wait == 0L) return
                delay(wait.coerceAtMost(1_000))
            }
        } finally {
            synchronized(lock) {
                waiting.computeIfPresent(priority) { _, n -> if (n > 1) n - 1 else null }
            }
        }
    }

    fun release() = synchronized(lock) { running-- }

    /** Returns true once if an announced ban has ended. */
    fun takeRecovered(): Boolean = synchronized(lock) {
        if (!banAnnounced || System.currentTimeMillis() < pauseUntil) return false
        banAnnounced = false
        true
    }

    fun succeeded() {
        val learned = synchronized(lock) {
            if (!everLimited) {
                if (++successes % SLOW_START_STEP == 0 && allowed < maxConcurrent) allowed++
                return
            }
            val floor = if (longBan) maxOf(minIntervalMs, LONG_BAN_INTERVAL_MS) else 0L
            val atBest = allowed >= maxConcurrent && intervalMs <= floor
            if (++successes < (if (longBan) LONG_BAN_RECOVER_EVERY else RECOVER_EVERY) || atBest) return
            successes = 0
            if (allowed < maxConcurrent) allowed++
            intervalMs = when {
                intervalMs <= floor -> intervalMs
                // On servers with long bans, don't go below one request per second.
                longBan -> maxOf(floor, intervalMs * 8 / 10)
                else -> (intervalMs * 9 / 10).let { if (it < minIntervalMs) 0 else it }
            }
            Limits(allowed, intervalMs, longBan, pauseUntil, System.currentTimeMillis())
        }
        onLearned(learned)
    }

    /** Returns the wait if this is a new limit event; null if it's part of an ongoing wait. */
    fun limited(retryAfterMs: Long): Long? {
        val result = synchronized(lock) {
            val now = System.currentTimeMillis()
            if (now < pauseUntil) return null
            successes = 0
            val backoff = if (retryAfterMs > 0) retryAfterMs.coerceAtMost(60 * 60_000L)
            else minOf(baseBackoffMs * 12, baseBackoffMs shl minOf(strikes, 4))
            longBan = longBan || backoff >= 60_000
            pauseUntil = now + backoff
            banAnnounced = true
            // If the first wave of requests was refused, this is a ban that was already running (while the app was closed or
            // started in the browser); our speed isn't to blame, so the setting doesn't change.
            val leftover = sinceBan <= allowed
            sinceBan = 0
            if (leftover) {
                starts.clear()
                return@synchronized backoff to Limits(allowed, intervalMs, longBan, pauseUntil, now)
            }
            everLimited = true
            strikes++
            val observed = if (starts.size >= 2) (starts.last() - starts.first()) / (starts.size - 1) else 0
            // Retrying is costly on servers with long bans: at most one request per second.
            val floor = if (longBan) maxOf(minIntervalMs, LONG_BAN_INTERVAL_MS) else minIntervalMs
            intervalMs = maxOf(intervalMs * 2, observed * if (longBan) 8 else 2, floor).coerceAtMost(60_000)
            allowed = (allowed / 2).coerceAtLeast(1)
            starts.clear()
            backoff to Limits(allowed, intervalMs, longBan, pauseUntil, now)
        }
        onLearned(result.second)
        return result.first
    }

    fun waitingUntil(): Long = synchronized(lock) { pauseUntil }
    fun waitingMs(): Long = synchronized(lock) { (pauseUntil - System.currentTimeMillis()).coerceAtLeast(0) }

    companion object {
        const val RECOVER_EVERY = 50
        const val LONG_BAN_RECOVER_EVERY = 20
        const val SLOW_START = 2
        const val SLOW_START_STEP = 4
        const val LONG_BAN_INTERVAL_MS = 1_000L
    }
}

/** The combined state of downloaders that fetch several tracks at once. */
class CombinedDownloader(private val parts: List<Downloader>) : Downloader {
    override val downloadedBytes: Long get() = parts.sumOf { it.downloadedBytes }
    override val totalBytes: Long
        get() {
            val totals = parts.map { it.totalBytes }
            return if (totals.any { it < 0 }) -1 else totals.sum()
        }
    override val connectionCount: Int get() = parts.sumOf { it.connectionCount }
    override val serverConnectionLimit: Int get() = parts.maxOf { it.serverConnectionLimit }

    override fun segmentInfos(): List<SegmentInfo> {
        val total = totalBytes
        val state = SegmentState(0, if (total > 0) total - 1 else -1, downloadedBytes)
        val infos = parts.mapNotNull { it.segmentInfos().firstOrNull() }
        val connected = infos.any { it.connected }
        val waiting = if (connected) null else infos.filter { it.active && it.lastError != null }.minByOrNull { it.retryAt }
        return listOf(
            SegmentInfo(
                state, active = infos.any { it.active }, connected = connected, lastError = waiting?.lastError,
                retryAt = waiting?.retryAt ?: 0, worker = 0,
            )
        )
    }
}

/** State of a stream segment: [DONE] waits in its own file to be merged, [MERGED] has been added to the main file. */
enum class StreamSegmentStatus { PENDING, DOWNLOADING, DONE, MERGED, FAILED, SKIPPED }

/** A segment on the Stream Management screen; [start] and [duration] in seconds, [error] is the server's error code. */
data class StreamSegmentInfo(
    val index: Int,
    val start: Double,
    val duration: Double,
    val status: StreamSegmentStatus,
    val bytes: Long,
    val error: String?,
    /** Host of the server that delivered the segment in this session; null if not known. */
    val source: String? = null,
)

/**
 * A server that stream segments come from. [segments], [bytes], [refused] (request limit responses) and [errors] count
 * this session; [waitingMs] is how long its ban still lasts, [limit] and [intervalMs] are its learned request limit.
 */
data class StreamSourceInfo(
    val host: String,
    val segments: Int,
    val bytes: Long,
    val active: Int,
    val refused: Int,
    val errors: Int,
    val lastError: String?,
    val waitingMs: Long,
    val limit: Int,
    val intervalMs: Long,
)

/**
 * Persistent state of an HLS download: how many segments and bytes from the start were added to the main file, which
 * segments were skipped while adding, and which failed (segment number → error code). Downloaded but not yet added segments stay in their own files.
 */
data class HlsProgress(
    val segments: Int,
    val bytes: Long,
    val skipped: List<Int> = emptyList(),
    val failed: Map<Int, String> = emptyMap(),
) {
    fun encode() = buildString {
        append("hls:$segments:$bytes")
        if (skipped.isNotEmpty() || failed.isNotEmpty()) {
            append(":s").append(skipped.joinToString(","))
            append(":f").append(failed.entries.joinToString(",") { "${it.key}~${it.value}" })
        }
    }

    companion object {
        fun decode(text: String?): HlsProgress? {
            val p = text?.split(':') ?: return null
            if ((p.size != 3 && p.size != 5) || p[0] != "hls") return null
            val segments = p[1].toIntOrNull() ?: return null
            val bytes = p[2].toLongOrNull() ?: return null
            if (p.size == 3) return HlsProgress(segments, bytes)
            val skipped = p[3].removePrefix("s").split(',').mapNotNull { it.toIntOrNull() }
            val failed = p[4].removePrefix("f").split(',').filter { '~' in it }
                .mapNotNull { e -> e.substringBefore('~').toIntOrNull()?.let { it to e.substringAfter('~') } }.toMap()
            return HlsProgress(segments, bytes, skipped, failed)
        }

        /** Progress per track, separated by ";"; old single-track records are read too. */
        fun decodeAll(text: String?): List<HlsProgress>? =
            text?.split(';')?.map { decode(it) ?: return null }?.takeIf { it.isNotEmpty() }

        fun encodeAll(list: List<HlsProgress>) = list.joinToString(";") { it.encode() }
    }
}

/**
 * Downloads an HLS media playlist. [download] fetches segments in parallel over [connections] connections, each into its
 * own file ([segmentDir]); a segment the server permanently fails doesn't stop the download, it's marked failed. [merge]
 * appends segments to the main file in order and deletes them; failed segments are skipped. When resuming, downloaded
 * segments are recognised from their files; of the failed ones only those in [retry] (all if null) are retried.
 * AES-128 encrypted segments are decrypted; TS segments disguised as images (with a PNG/JPEG header prepended) are cleaned.
 */
class HlsDownloader(
    private val client: OkHttpClient,
    private val media: HlsMedia,
    private val options: RequestOptions,
    private val connections: Int,
    private val sink: RandomAccessSink,
    private val segmentDir: File = Files.createTempDirectory("hls").toFile(),
    resume: HlsProgress? = null,
    private val retry: Set<Int>? = null,
    private val throttles: List<Throttle> = emptyList(),
    private val networkGate: suspend () -> Unit = {},
    private val onCheckpoint: (HlsProgress) -> Unit = {},
    private val checkpointIntervalMs: Long = 2_000,
    private val maxRetries: Int = 8,
    private val gate: RateGate = RateGate(connections),
    /** The request gate of the address's server; limits are learned per server. */
    private val gateFor: (String) -> RateGate = { gate },
    /** Give up if no segment arrives for this long because of request limits. */
    private val rateLimitGiveUpMs: Long = 15 * 60_000L,
    private val onEvent: (EngineEvent) -> Unit = {},
) : Downloader {

    private val segments = media.segments
    private val startIndex = resume?.segments?.coerceIn(0, segments.size) ?: 0
    private val written = AtomicLong(if (startIndex > 0) resume!!.bytes else 0)
    /** Number of segments from the start that were added to the main file or skipped. */
    @Volatile private var prefix = startIndex
    private val skipped = Collections.synchronizedList(ArrayList(resume?.skipped.orEmpty().filter { it < startIndex }))
    private val failed = ConcurrentHashMap(resume?.failed.orEmpty().filterKeys { it in startIndex until segments.size })
    private val status = AtomicReferenceArray<StreamSegmentStatus>(segments.size)
    private val sizes = AtomicLongArray(segments.size)
    private val starts = DoubleArray(segments.size).also { s -> for (i in 1 until s.size) s[i] = s[i - 1] + segments[i - 1].duration }
    /** Bytes of segments waiting in their own files. */
    private val stored = AtomicLong(0)
    /** Bytes received by requests still in progress. */
    private val pending = AtomicLong(0)
    private val active = AtomicInteger(0)
    private val sources = ConcurrentHashMap<String, SourceCounter>()
    private val mergeTotal = AtomicLong(0)
    private val mergeDone = AtomicLong(0)
    private val servedBy = AtomicReferenceArray<String>(segments.size)
    private val keys = ConcurrentHashMap<String, ByteArray>()
    private val keyLock = Mutex()
    private val checkpointLock = Any()
    @Volatile private var lastCheckpoint = 0L
    @Volatile private var finished = false
    @Volatile private var lastProgressAt = System.currentTimeMillis()

    init {
        for (i in segments.indices) {
            val f = fileOf(i)
            status.set(
                i,
                when {
                    i < startIndex -> if (i in skipped) StreamSegmentStatus.SKIPPED else StreamSegmentStatus.MERGED
                    f.isFile -> {
                        sizes.set(i, f.length())
                        stored.addAndGet(f.length())
                        failed.remove(i)
                        StreamSegmentStatus.DONE
                    }
                    failed.containsKey(i) -> StreamSegmentStatus.FAILED
                    else -> StreamSegmentStatus.PENDING
                }
            )
        }
    }

    override val downloadedBytes: Long get() = written.get() + stored.get() + pending.get()

    /** Bytes written to disk: those in the main file and segments waiting in their own files. */
    val savedBytes: Long get() = written.get() + stored.get()

    override val totalBytes: Long
        get() {
            if (finished) return written.get()
            var have = 0
            for (i in segments.indices) {
                val s = status.get(i)
                if (s == StreamSegmentStatus.DONE || s == StreamSegmentStatus.MERGED) have++
            }
            if (have == 0) return -1
            val estimate = (written.get() + stored.get()) * segments.size / have
            return maxOf(estimate, downloadedBytes + 1)
        }

    override val connectionCount: Int get() = active.get()
    override val serverConnectionLimit: Int get() = if (gate.limited) gate.limit else 0

    /** Number of segments that couldn't be downloaded. */
    val failedCount: Int get() = failed.size

    override fun segmentInfos(): List<SegmentInfo> {
        val total = totalBytes
        val state = SegmentState(0, if (total > 0) total - 1 else -1, downloadedBytes)
        val waitUntil = gate.waitingUntil()
        val waiting = waitUntil > System.currentTimeMillis()
        return listOf(
            SegmentInfo(
                state, active = !finished && (0 until segments.size).any { status.get(it).let { st -> st == StreamSegmentStatus.PENDING || st == StreamSegmentStatus.DOWNLOADING } },
                connected = !waiting && (active.get() > 0 || System.currentTimeMillis() - lastProgressAt < RECEIVING_GRACE_MS),
                lastError = if (waiting) "Server request limit" else null, retryAt = if (waiting) waitUntil else 0, worker = 0,
            )
        )
    }

    fun streamSegments(): List<StreamSegmentInfo> = List(segments.size) { i ->
        StreamSegmentInfo(i, starts[i], segments[i].duration, status.get(i), sizes.get(i), failed[i], servedBy.get(i))
    }

    private class SourceCounter {
        val segments = AtomicInteger()
        val bytes = AtomicLong()
        val active = AtomicInteger()
        val refused = AtomicInteger()
        val errors = AtomicInteger()
        @Volatile var lastError: String? = null
    }

    /** Every server the segments come from (each mirror, or the playlist's segment server) with what it delivered this session. */
    fun sources(): List<StreamSourceInfo> {
        val bases = media.mirrors.ifEmpty { listOfNotNull(segments.firstOrNull()?.url) }
        val hosts = (bases.map(::hostOf) + sources.keys).distinct()
        return hosts.map { host ->
            val c = sources[host]
            val gate = gateFor(bases.firstOrNull { hostOf(it) == host } ?: "https://$host/")
            StreamSourceInfo(
                host, c?.segments?.get() ?: 0, c?.bytes?.get() ?: 0, c?.active?.get() ?: 0, c?.refused?.get() ?: 0,
                c?.errors?.get() ?: 0, c?.lastError, gate.waitingMs(), gate.limit, gate.interval,
            )
        }
    }

    /** Downloads and merges; fails without merging if any segment couldn't be downloaded. */
    suspend fun run(): HlsProgress {
        val missing = download()
        if (missing > 0) throw DownloadError.Unknown("$missing segments couldn't be downloaded")
        return merge()
    }

    /** Downloads missing segments into their own files; returns the number that couldn't be downloaded. */
    suspend fun download(): Int = withContext(Dispatchers.IO) {
        if (!media.endList) throw DownloadError.Unknown("Live streams can't be downloaded yet")
        if (segments.isEmpty()) throw DownloadError.Unknown("The playlist has no segments")
        segmentDir.mkdirs()
        if (startIndex == 0) {
            media.init?.let { init ->
                val f = File(segmentDir, INIT)
                if (!f.isFile) save(f, fetch(init.url, init.range, -1))
            }
        }
        val queue = segments.indices.filter { i ->
            when (status.get(i)) {
                StreamSegmentStatus.PENDING, StreamSegmentStatus.DOWNLOADING -> true
                StreamSegmentStatus.FAILED -> retry == null || i in retry
                else -> false
            }
        }
        for (i in queue) {
            failed.remove(i)
            status.set(i, StreamSegmentStatus.PENDING)
        }
        val work = Channel<Int>(Channel.UNLIMITED)
        queue.forEach { work.trySend(it) }
        work.close()
        val failedNow = AtomicInteger(0)
        val firstError = AtomicReference<DownloadError.Http?>(null)
        lastCheckpoint = System.currentTimeMillis()
        try {
            coroutineScope {
                repeat(connections.coerceIn(1, 16)) {
                    launch {
                        for (i in work) {
                            fetchSegment(i)?.let { e ->
                                failedNow.incrementAndGet()
                                firstError.compareAndSet(null, e)
                            }
                            maybeCheckpoint()
                        }
                    }
                }
            }
        } catch (e: Throwable) {
            withContext(NonCancellable) { checkpoint() }
            throw e
        }
        checkpoint()
        // If no segment came down at all, the problem isn't individual segments but the connection itself.
        val anyDone = segments.indices.any { status.get(it) == StreamSegmentStatus.DONE || status.get(it) == StreamSegmentStatus.MERGED }
        if (!anyDone && queue.size > 3 && failedNow.get() == queue.size) firstError.get()?.let { throw it }
        failed.size
    }

    /** Appends downloaded segments to the main file in order; skips the ones that failed. */
    /** Bytes added to the main file so far by [merge] and the bytes it had to add when it started. */
    fun mergeProgress(): Pair<Long, Long> = mergeDone.get() to (mergeTotal.get().takeIf { it > 0 } ?: stored.get())

    suspend fun merge(): HlsProgress = withContext(Dispatchers.IO) {
        sink.truncate(written.get())
        mergeDone.set(0)
        mergeTotal.set(stored.get() + File(segmentDir, INIT).let { if (prefix == 0 && written.get() == 0L && it.isFile) it.length() else 0 })
        val merged = ArrayList<File>()
        try {
            val init = File(segmentDir, INIT)
            if (prefix == 0 && written.get() == 0L && init.isFile) {
                append(init)
                merged += init
            }
            for (i in prefix until segments.size) {
                when (status.get(i)) {
                    StreamSegmentStatus.DONE -> {
                        val f = fileOf(i)
                        append(f)
                        stored.addAndGet(-f.length())
                        merged += f
                        status.set(i, StreamSegmentStatus.MERGED)
                    }
                    StreamSegmentStatus.MERGED, StreamSegmentStatus.SKIPPED -> {}
                    else -> {
                        skipped += i
                        failed.remove(i)
                        status.set(i, StreamSegmentStatus.SKIPPED)
                    }
                }
                prefix = i + 1
                if (System.currentTimeMillis() - lastCheckpoint >= checkpointIntervalMs) {
                    checkpoint()
                    merged.forEach { it.delete() }
                    merged.clear()
                }
            }
        } catch (e: Throwable) {
            withContext(NonCancellable) { checkpoint() }
            merged.forEach { it.delete() }
            throw e
        }
        finished = true
        checkpoint()
        segmentDir.deleteRecursively()
        if (skipped.isNotEmpty()) onEvent(EngineEvent.SegmentsSkipped(skipped.size, skipped.sumOf { segments[it].duration }))
        HlsProgress(segments.size, written.get(), skipped.toList())
    }

    private fun fileOf(i: Int) = File(segmentDir, "%06d.seg".format(i))

    private fun maybeCheckpoint() {
        synchronized(checkpointLock) {
            if (System.currentTimeMillis() - lastCheckpoint < checkpointIntervalMs) return
            lastCheckpoint = System.currentTimeMillis()
        }
        checkpoint()
    }

    private fun checkpoint() {
        synchronized(checkpointLock) {
            lastCheckpoint = System.currentTimeMillis()
            try {
                sink.sync()
                onCheckpoint(HlsProgress(prefix, written.get(), skipped.toList(), failed.toMap()))
            } catch (e: IOException) {
                onEvent(EngineEvent.CheckpointFailed(e.message ?: e.javaClass.simpleName))
            }
        }
    }

    private fun save(f: File, data: ByteArray) {
        val tmp = File(f.parentFile, f.name + ".tmp")
        try {
            tmp.writeBytes(data)
            if (!tmp.renameTo(f)) throw IOException("Could not save segment file: ${f.name}")
        } catch (e: IOException) {
            throw DownloadError.Storage(e.message ?: e.javaClass.simpleName, e)
        }
    }

    private fun append(f: File) {
        val buf = ByteArray(256 * 1024)
        try {
            f.inputStream().use { input ->
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    sink.write(written.get(), ByteBuffer.wrap(buf, 0, n))
                    written.addAndGet(n.toLong())
                    mergeDone.addAndGet(n.toLong())
                }
            }
        } catch (e: IOException) {
            throw DownloadError.Storage(e.message ?: e.javaClass.simpleName, e)
        }
    }

    /** Downloads a segment into its own file; if the server fails it permanently, marks it failed and returns the error. */
    private suspend fun fetchSegment(i: Int): DownloadError.Http? {
        status.set(i, StreamSegmentStatus.DOWNLOADING)
        val seg = segments[i]
        val data = try {
            val raw = fetch(seg.url, seg.range, i.toLong())
            pending.addAndGet(-raw.size.toLong())
            lastProgressAt = System.currentTimeMillis()
            val key = seg.key
            val plain = if (key == null) raw else decrypt(raw, key, seg.sequence)
            if (media.isTs) stripDisguise(plain) else plain
        } catch (e: DownloadError.Http) {
            failed[i] = e.code.toString()
            status.set(i, StreamSegmentStatus.FAILED)
            return e
        } catch (e: Throwable) {
            status.set(i, StreamSegmentStatus.PENDING)
            throw e
        }
        save(fileOf(i), data)
        sizes.set(i, data.size.toLong())
        stored.addAndGet(data.size.toLong())
        status.set(i, StreamSegmentStatus.DONE)
        return null
    }

    /** The stream's current state, to explain a slowdown. */
    data class Diagnosis(
        val remaining: Int, val averageSegment: Long, val active: Int, val intervalMs: Long,
        val mirrors: List<Pair<String, Long>>,
    )

    fun diagnosis(): Diagnosis {
        var remaining = 0
        var done = 0
        for (i in segments.indices) when (status.get(i)) {
            StreamSegmentStatus.PENDING, StreamSegmentStatus.DOWNLOADING -> remaining++
            StreamSegmentStatus.DONE, StreamSegmentStatus.MERGED -> done++
            else -> {}
        }
        val bases = media.mirrors.ifEmpty { listOfNotNull(segments.firstOrNull()?.url) }
        return Diagnosis(
            remaining, if (done > 0) savedBytes / done else 0, active.get(),
            bases.maxOfOrNull { gateFor(it).interval } ?: 0,
            bases.map { hostOf(it) to gateFor(it).waitingMs() },
        )
    }

    private fun hostOf(url: String) = runCatching { java.net.URI(url).host }.getOrNull() ?: url

    /** The mirror prefix the address belongs to; null if there are no mirrors. */
    private fun mirrorOf(url: String): String? = media.mirrors.filter { url.startsWith(it) }.maxByOrNull { it.length }

    /** A segment on a banned mirror is requested from an unbanned one; if all are banned, the one whose ban ends first is used. */
    private fun mirrorUrl(url: String, index: Long): String {
        val own = mirrorOf(url) ?: return url
        if (gateFor(url).waitingMs() == 0L) return url
        val path = url.substring(own.length)
        val others = media.mirrors.filter { it != own }
        val start = (index % others.size).toInt().coerceAtLeast(0)
        val rotated = others.drop(start) + others.take(start)
        val free = rotated.firstOrNull { gateFor(it + path).waitingMs() == 0L }
            ?: (rotated + own).minBy { gateFor(it + path).waitingMs() }
        return free + path
    }

    private suspend fun fetch(original: String, range: LongRange?, index: Long): ByteArray {
        var attempt = 0
        while (true) {
            networkGate()
            var received = 0L
            var retryIn = 0L
            val gated = index >= 0
            val url = if (gated) mirrorUrl(original, index) else original
            val gate = gateFor(url)
            if (gated && media.mirrors.isNotEmpty() && gate.takeRecovered()) onEvent(EngineEvent.MirrorRecovered(hostOf(url)))
            if (gated) gate.acquire(index)
            active.incrementAndGet()
            val source = sources.computeIfAbsent(hostOf(url)) { SourceCounter() }
            source.active.incrementAndGet()
            try {
                val b = Http.requestBuilder(url, options)
                range?.let { b.header("Range", "bytes=${it.first}-${it.last}") }
                val resp = try {
                    client.newCall(b.build()).await()
                } catch (e: IOException) {
                    throw DownloadError.Network(e.message ?: e.javaClass.simpleName, e)
                }
                resp.use {
                    if (Http.isChallenge(resp)) throw DownloadError.Challenge(resp.code, Http.describe(resp))
                    if (!resp.isSuccessful) {
                        if (resp.code == 408 || resp.code == 429 || resp.code >= 500) {
                            throw DownloadError.Network(Http.describe(resp), httpCode = resp.code, retryAfterMs = Http.retryAfterMs(resp.header("Retry-After")) ?: 0)
                        }
                        throw DownloadError.Http(resp.code, Http.describe(resp))
                    }
                    val out = ByteArrayOutputStream(resp.body.contentLength().takeIf { it in 1..(64L shl 20) }?.toInt() ?: (256 * 1024))
                    val buf = ByteArray(64 * 1024)
                    val input = resp.body.byteStream()
                    try {
                        while (true) {
                            val n = input.read(buf)
                            if (n < 0) break
                            for (t in throttles) t.acquire(n)
                            out.write(buf, 0, n)
                            received += n
                            pending.addAndGet(n.toLong())
                        }
                    } catch (e: IOException) {
                        throw DownloadError.Network(e.message ?: e.javaClass.simpleName, e)
                    }
                    if (index < 0) pending.addAndGet(-received) else gate.succeeded()
                    source.segments.incrementAndGet()
                    source.bytes.addAndGet(received)
                    if (index >= 0 && index < segments.size) servedBy.set(index.toInt(), hostOf(url))
                    return out.toByteArray()
                }
            } catch (e: DownloadError.Network) {
                pending.addAndGet(-received)
                source.lastError = e.message
                if (e.httpCode == 429 || e.httpCode == 503) {
                    source.refused.incrementAndGet()
                    if (System.currentTimeMillis() - lastProgressAt > rateLimitGiveUpMs) throw e
                    gate.limited(e.retryAfterMs)?.let { wait ->
                        val free = if (mirrorOf(url) == null) emptyList()
                        else media.mirrors.filter { gateFor(it).waitingMs() == 0L }.map(::hostOf)
                        onEvent(
                            if (free.isNotEmpty()) EngineEvent.MirrorLimited(hostOf(url), wait, free, e.message ?: "")
                            else EngineEvent.RequestLimit(gate.interval, gate.limit, wait, e.message ?: "")
                        )
                    }
                    retryIn = if (gated && mirrorOf(url) != null) 0 else 500
                } else {
                    source.errors.incrementAndGet()
                    attempt++
                    if (attempt > maxRetries) throw e
                    onEvent(EngineEvent.SegmentRetry(index, e.message ?: "", attempt, maxRetries))
                    retryIn = maxOf(minOf(30_000L, 1_000L shl minOf(attempt - 1, 5)), e.retryAfterMs)
                }
            } catch (e: DownloadError) {
                source.errors.incrementAndGet()
                source.lastError = e.message
                throw e
            } finally {
                source.active.decrementAndGet()
                active.decrementAndGet()
                if (gated) gate.release()
            }
            // The connection slot is released while waiting; the request-limit wait continues inside gate.acquire().
            delay(retryIn)
        }
    }

    private suspend fun keyBytes(key: HlsKey): ByteArray {
        val uri = key.uri ?: throw DownloadError.Unknown("The encryption key has no address")
        keys[uri]?.let { return it }
        return keyLock.withLock {
            keys[uri] ?: fetch(uri, null, -1).also { data ->
                if (data.size != 16) throw DownloadError.Unknown("Invalid encryption key (${data.size} bytes)")
                keys[uri] = data
            }
        }
    }

    private suspend fun decrypt(data: ByteArray, key: HlsKey, sequence: Long): ByteArray {
        if (key.method != "AES-128") throw DownloadError.Unknown("${key.method} encrypted (DRM) streams can't be downloaded")
        val secret = SecretKeySpec(keyBytes(key), "AES")
        val iv = key.iv ?: ByteBuffer.allocate(16).putLong(8, sequence).array()
        val direct = if (data.size % 16 == 0) decryptFrom(data, 0, secret, iv) else null
        if (direct != null && (!media.isTs || direct.firstOrNull() == SYNC)) return direct
        // A fake image header may be prepended to the encrypted data: look for where the encrypted part starts.
        if (media.isTs) {
            findCipherStart(data, secret, iv)?.let { start -> decryptFrom(data, start, secret, iv)?.let { return it } }
        }
        return direct ?: throw DownloadError.Unknown("Could not decrypt segment (${data.size} bytes)")
    }

    private fun decryptFrom(data: ByteArray, start: Int, secret: SecretKeySpec, iv: ByteArray): ByteArray? {
        val len = data.size - start
        if (len <= 0 || len % 16 != 0) return null
        return runCatching {
            Cipher.getInstance("AES/CBC/PKCS5Padding").apply { init(Cipher.DECRYPT_MODE, secret, IvParameterSpec(iv)) }.doFinal(data, start, len)
        }.recoverCatching {
            // Some servers encrypt without padding.
            Cipher.getInstance("AES/CBC/NoPadding").apply { init(Cipher.DECRYPT_MODE, secret, IvParameterSpec(iv)) }.doFinal(data, start, len)
        }.getOrNull()
    }

    /**
     * In CBC each block can be decrypted with the previous encrypted block, so at candidate starts only a few blocks are
     * decrypted and TS sync bytes (0x47 at positions 0, 188 and 376) are looked for.
     */
    private fun findCipherStart(data: ByteArray, secret: SecretKeySpec, iv: ByteArray): Int? {
        val ecb = Cipher.getInstance("AES/ECB/NoPadding").apply { init(Cipher.DECRYPT_MODE, secret) }
        fun plainByte(start: Int, offset: Int): Byte? {
            val block = offset / 16
            val at = start + block * 16
            if (at + 16 > data.size) return null
            val decrypted = ecb.doFinal(data, at, 16)
            val previous = if (block == 0) iv[offset % 16] else data[at - 16 + offset % 16]
            return (decrypted[offset % 16].toInt() xor previous.toInt()).toByte()
        }
        var start = data.size % 16
        val limit = minOf(data.size - 16, 256 * 1024)
        while (start <= limit) {
            if (plainByte(start, 0) == SYNC && plainByte(start, TS_PACKET).let { it == null || it == SYNC } &&
                plainByte(start, 2 * TS_PACKET).let { it == null || it == SYNC }
            ) return start
            start += 16
        }
        return null
    }

    companion object {
        /** A stream that received data this recently counts as receiving even between two segment requests. */
        private const val RECEIVING_GRACE_MS = 3_000L
        private const val INIT = "init.seg"
        private const val TS_PACKET = 188
        private const val SYNC = 0x47.toByte()

        /**
         * MPEG-TS packets start with 0x47 and repeat every 188 bytes. In segments with a fake image header prepended, the first
         * position where the real stream starts is looked for; if none is found the data is left as is.
         */
        fun stripDisguise(data: ByteArray): ByteArray {
            if (data.isEmpty() || isTsAt(data, 0)) return data
            val limit = minOf(data.size - 1, 256 * 1024)
            for (o in 1..limit) {
                if (isTsAt(data, o)) return data.copyOfRange(o, data.size)
            }
            return data
        }

        private fun isTsAt(data: ByteArray, o: Int): Boolean {
            if (data[o] != SYNC) return false
            val checks = minOf(3, (data.size - o - 1) / TS_PACKET)
            if (checks == 0) return data.size - o == TS_PACKET || data.size - o < TS_PACKET && o == 0
            for (k in 1..checks) if (data[o + k * TS_PACKET] != SYNC) return false
            return true
        }
    }
}
