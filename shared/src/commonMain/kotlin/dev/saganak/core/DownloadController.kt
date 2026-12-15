package dev.saganak.core

import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadRepository
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.data.NetworkRule
import dev.saganak.data.Prefs
import dev.saganak.data.Settings
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.Checksums
import dev.saganak.engine.DownloadError
import dev.saganak.engine.DownloadSpec
import dev.saganak.engine.Http
import dev.saganak.engine.ProbeResult
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.Prober
import dev.saganak.engine.SegmentState
import dev.saganak.engine.Downloader
import dev.saganak.engine.Hls
import dev.saganak.engine.Dash
import dev.saganak.engine.HlsDownloader
import dev.saganak.engine.CombinedDownloader
import dev.saganak.engine.Ffmpeg
import dev.saganak.engine.FileChannelSink
import dev.saganak.engine.HlsStream
import dev.saganak.engine.Http.await
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.RateGate
import dev.saganak.engine.HlsProgress
import dev.saganak.engine.HlsMedia
import dev.saganak.engine.Mp4Faststart
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSourceInfo
import dev.saganak.engine.SegmentedDownloader
import dev.saganak.engine.SlowdownDetector
import dev.saganak.engine.SpeedMeter
import dev.saganak.engine.Throttle
import dev.saganak.engine.RandomAccessSink
import dev.saganak.storage.DownloadTarget
import dev.saganak.storage.Storage
import kotlinx.coroutines.CancellationException
import dev.saganak.data.LogCategory
import dev.saganak.data.LogLevel
import dev.saganak.engine.EngineEvent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.io.IOException
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.min

/** Live (non-persistent) statistics of a running download. */
/** A track on the Stream Management screen: the video or an audio track named [name]/[language]. */
data class StreamTrackView(
    val audio: Boolean,
    val name: String?,
    val language: String?,
    val segments: List<StreamSegmentInfo>,
    val sources: List<StreamSourceInfo> = emptyList(),
)

data class LiveStats(
    val downloaded: Long,
    val total: Long,
    val speed: Long,
    val eta: Long,
    val connections: Int,
    val segments: List<SegmentState>,
    val history: List<Long>,
    val threads: List<ThreadStats> = emptyList(),
    /** If the server refuses extra connections, the number it allows; else 0. */
    val serverLimit: Int = 0,
    val rangeThrottled: Boolean = false,
    val merge: MergeProgress? = null,
)

enum class MergeStage { JOINING, MUXING, FINALIZING, SAVING }

/**
 * Progress of turning a finished stream into its file, through [stages]; [step] is the current one's number from 1. [done] and [total] are bytes, except for
 * [MergeStage.MUXING] where they are milliseconds of media written; [speed] is bytes per second, [eta] seconds (-1 if
 * unknown), [factor] how many times faster than real time ffmpeg works.
 */
data class MergeProgress(
    val stage: MergeStage,
    val stages: List<MergeStage>,
    val done: Long,
    val total: Long,
    val speed: Long,
    val eta: Long,
    val elapsedMs: Long,
    val outputBytes: Long = 0,
    val factor: Double = 0.0,
    val audioTracks: Int = 0,
    val subtitles: Int = 0,
) {
    val step: Int get() = stages.indexOf(stage) + 1
}

enum class ThreadState { RECEIVING, CONNECTING, REFUSED, IDLE, DONE }

/** One connection's segment, progress and speed. */
data class ThreadStats(
    val segment: SegmentState,
    val speed: Long,
    val state: ThreadState,
    val error: String? = null,
    val retryAt: Long = 0,
    val worker: Int = -1,
)

sealed interface RefreshResult {
    data object Ok : RefreshResult
    data class SizeMismatch(val expected: Long, val actual: Long) : RefreshResult
    data object FileChanged : RefreshResult
    data class Error(val message: String) : RefreshResult
}

/**
 * Queue, concurrency, retry, network waiting and scheduling logic.
 * Each running download runs in its own coroutine with [SegmentedDownloader].
 */
class DownloadController(
    private val platform: Platform,
    private val repo: DownloadRepository,
    private val prefs: Prefs,
    private val storage: Storage,
    private val network: NetworkMonitor,
    private val scheduler: Scheduler,
    private val notifier: DownloadNotifier,
    private val stats: StatsRecorder,
    private val log: Logger,
) {
    private enum class StopReason { USER_PAUSE, SYSTEM_TIMEOUT, BACKGROUND, DISCARD }

    private class Running(val id: Long) {
        lateinit var job: Job
        @Volatile var stopReason: StopReason? = null
        @Volatile var downloader: Downloader? = null
        @Volatile var stream: StreamTracks? = null
        val throttle = Throttle(0)
        val meter = SpeedMeter()
        val slowdown = SlowdownDetector()
        val history = ArrayDeque<Long>()
        val threadMeters = HashMap<Long, SpeedMeter>()
        @Volatile var url: String = ""
        @Volatile var lastDownloaded = 0L
        @Volatile var baseActiveMs = 0L
        @Volatile var sessionStart = 0L
        @Volatile var merge: MergeTracker? = null

        fun activeMs(): Long = baseActiveMs + if (sessionStart > 0) System.currentTimeMillis() - sessionStart else 0
    }

    private class MergeTracker(val stages: List<MergeStage>, val audioTracks: Int, val subtitles: Int) {
        val startedAt = System.currentTimeMillis()
        @Volatile var stage = MergeStage.JOINING
        @Volatile var done = 0L
        @Volatile var total = 0L
        @Volatile var outputBytes = 0L
        @Volatile var factor = 0.0
        @Volatile private var meter = SpeedMeter()

        fun enter(stage: MergeStage, total: Long) {
            this.stage = stage
            this.total = total
            done = 0
            outputBytes = 0
            factor = 0.0
            meter = SpeedMeter()
        }

        fun snapshot(): MergeProgress {
            val speed = meter.sample(if (stage == MergeStage.MUXING) outputBytes else done)
            val eta = when {
                total <= 0 -> -1
                stage == MergeStage.MUXING -> if (factor > 0) ((total - done) / 1000.0 / factor).toLong() else -1
                else -> SpeedMeter.eta(total - done, speed)
            }
            return MergeProgress(
                stage, stages, done, total, speed, eta, System.currentTimeMillis() - startedAt, outputBytes, factor,
                audioTracks, subtitles,
            )
        }
    }

    private class StreamTracks(val stream: HlsStream, val downloaders: List<HlsDownloader>) {
        fun view() = stream.tracks.mapIndexed { i, t -> StreamTrackView(i > 0, t.name, t.language, downloaders[i].streamSegments(), downloaders[i].sources()) }
    }

    /** What the user asked for a stream: retry only the chosen segments, or merge with the missing ones left out. */
    private class StreamOrder(val retry: Map<Int, Set<Int>>, val merge: Boolean)

    private val streamOrders = ConcurrentHashMap<Long, StreamOrder>()
    /** Segment states of streams that aren't running; filled in as the screen opens. */
    private val streamViews = ConcurrentHashMap<Long, StreamTracks>()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val pumpLock = Mutex()
    private val running = ConcurrentHashMap<Long, Running>()

    private val _live = MutableStateFlow<Map<Long, LiveStats>>(emptyMap())
    val live: StateFlow<Map<Long, LiveStats>> = _live.asStateFlow()

    private val _activeIds = MutableStateFlow<Set<Long>>(emptySet())
    val activeIds: StateFlow<Set<Long>> = _activeIds.asStateFlow()

    private val globalThrottle = Throttle(prefs.current.globalSpeedLimit)

    init {
        Http.defaultUserAgent = prefs.current.effectiveUserAgent
    }
    private val rateGates = HashMap<String, RateGate>()
    @Volatile private var client = Http.newClient(useHttp2 = prefs.current.useHttp2)
    private var clientHttp2 = prefs.current.useHttp2

    val httpClient get() = client

    init {
        val resume = prefs.current.autoResume
        repo.items.value.filter { it.status.isRunning }.forEach { item ->
            repo.update(item.id) { it.copy(status = if (resume) DownloadStatus.QUEUED else DownloadStatus.PAUSED) }
        }
        scope.launch {
            network.state.collect { n ->
                val text = if (!n.connected) str(Res.string.log_net_none) else listOfNotNull(
                    n.type?.let { str(netTypeLabel(it)) },
                    str(if (n.unmetered) Res.string.log_net_unmetered else Res.string.log_net_metered),
                ).joinToString(" · ")
                log.log(LogLevel.DEBUG, LogCategory.NETWORK, Res.string.log_net_state, text)
            }
        }
        scope.launch {
            prefs.settings.drop(1).collect { s ->
                if (globalThrottle.bytesPerSecond != s.globalSpeedLimit) globalThrottle.bytesPerSecond = s.globalSpeedLimit
                Http.defaultUserAgent = s.effectiveUserAgent
                if (clientHttp2 != s.useHttp2) {
                    clientHttp2 = s.useHttp2
                    client = Http.newClient(useHttp2 = s.useHttp2)
                }
                pump()
            }
        }
    }

    /** Releases idle connections and SQLite caches when the UI is hidden and nothing is downloading. */
    fun trimMemory() {
        if (running.isNotEmpty()) return
        // Closing connections sends a TLS close record; it can't be done on the main thread.
        scope.launch(Dispatchers.IO) {
            if (running.isEmpty()) client.connectionPool.evictAll()
            platform.releaseMemory()
        }
    }

    /** Starts what's queued. Must be called in the foreground (activity, notification action, alarm). */
    fun start() = pump()

    suspend fun probe(url: String, item: DownloadItem): ProbeResult = Prober(client).probe(url, item.options).also(::rememberBounded)

    private fun rememberBounded(p: ProbeResult) {
        if (p.boundedRanges) hostOf(p.finalUrl)?.let(prefs::setHostBounded)
    }

    /** The tracks to download if the link is an HLS or DASH stream; null otherwise. */
    suspend fun probeStream(url: String, options: RequestOptions, choice: StreamChoice = StreamChoice()): HlsStream? =
        withContext(Dispatchers.IO) { Hls.loadStream(client, url, options, platform.ffmpeg != null, choice) }

    suspend fun enqueue(items: List<DownloadItem>): List<DownloadItem> {
        val saved = repo.insert(items)
        for (item in saved) {
            log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_added, item.connections, item = item, detail = item.url)
            if (item.status == DownloadStatus.SCHEDULED) {
                scheduler.schedule(item.id, item.scheduledAt)
                log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_scheduled, formatTime(item.scheduledAt), item = item)
            }
        }
        pump()
        return saved
    }

    fun pause(ids: Collection<Long>) {
        for (id in ids) {
            val r = running[id]
            if (r != null) {
                r.stopReason = StopReason.USER_PAUSE
                r.job.cancel()
            } else {
                repo.update(id) {
                    if (it.status.isPending) {
                        scheduler.cancel(id)
                        log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_paused_user, item = it)
                        it.copy(status = DownloadStatus.PAUSED)
                    } else it
                }
            }
        }
    }

    /** [skipNonResumable]: devam edemeyecek indirmeler soru sorulamayan yerlerden (bildirim) durdurulmaz. */
    fun pauseAll(skipNonResumable: Boolean = false) = pause(
        repo.items.value
            .filter { it.status.canPause && !(skipNonResumable && it.resumeSupport == ResumeSupport.NOT_SUPPORTED) }
            .map { it.id }
    )

    fun resume(ids: Collection<Long>) {
        val restartIds = mutableListOf<Long>()
        for (id in ids) {
            if (running.containsKey(id)) continue
            val item = repo.get(id) ?: continue
            if (!item.status.canResume && item.status != DownloadStatus.SCHEDULED) continue
            if (item.errorKind == ErrorKind.FILE_CHANGED || item.errorKind == ErrorKind.RESUME_UNSUPPORTED) {
                restartIds += id
                continue
            }
            scheduler.cancel(id)
            repo.update(id) { it.copy(status = DownloadStatus.QUEUED, errorKind = null, errorMessage = null) }
            log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_resumed, item = item)
        }
        if (restartIds.isNotEmpty()) restart(restartIds) else pump()
    }

    /** The stream's segment states; null if it isn't a stream or the playlist can't be fetched. */
    suspend fun streamSegments(id: Long): List<StreamTrackView>? {
        running[id]?.stream?.let { return it.view() }
        streamViews[id]?.let { return it.view() }
        val item = repo.get(id) ?: return null
        val saved = HlsProgress.decodeAll(item.segments) ?: return null
        val partRef = item.partRef ?: return null
        val tracks = withContext(Dispatchers.IO) {
            val stream = runCatching { Hls.loadStream(client, item.finalUrl ?: item.url, item.options, platform.ffmpeg != null, item.stream ?: StreamChoice()) }.getOrNull()
                ?: return@withContext null
            if (stream.tracks.size != saved.size) return@withContext null
            StreamTracks(stream, stream.tracks.mapIndexed { i, t ->
                HlsDownloader(client, t.media, item.options, 1, NoSink, segmentDir(partRef, id, i), resume = saved[i])
            })
        } ?: return null
        if (!running.containsKey(id)) streamViews[id] = tracks
        return tracks.view()
    }

    /** Retries the chosen failed segments; other failed segments are left alone. */
    fun retryStreamSegments(id: Long, track: Int, indices: Set<Int>) = orderStream(id, StreamOrder(mapOf(track to indices), merge = false))

    /** Merges, skipping the segments that couldn't be downloaded. */
    fun mergeStream(id: Long) = orderStream(id, StreamOrder(emptyMap(), merge = true))

    /** A download that just went to review may still be winding down; the order waits for it instead of being dropped. */
    private fun orderStream(id: Long, order: StreamOrder) {
        val r = running[id]
        if (r != null && repo.get(id)?.status != DownloadStatus.REVIEW) return
        scope.launch {
            if (r != null) runCatching { r.job }.getOrNull()?.join()
            if (running.containsKey(id)) return@launch
            streamOrders[id] = order
            resume(listOf(id))
        }
    }

    fun resumeAll() = resume(repo.items.value.filter { it.status.canResume }.map { it.id })

    fun restart(ids: Collection<Long>) {
        scope.launch {
            for (id in ids) {
                stopAndJoin(id)
                val item = repo.get(id) ?: continue
                item.partRef?.let { ref -> runCatching { storage.target(item).delete(ref) } }
                runCatching { deleteTrackFiles(item) }
                scheduler.cancel(id)
                log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_restarted, item = item)
                repo.update(id) {
                    it.copy(
                        status = DownloadStatus.QUEUED, downloadedBytes = 0, segments = null, partRef = null,
                        fileRef = null, probed = false, errorKind = null, errorMessage = null, finishedAt = 0,
                        checksumActual = null, activeMs = 0,
                    )
                }
                notifier.cancel(id)
            }
            pump()
        }
    }

    private val _deleteFailures = MutableSharedFlow<List<String>>(extraBufferCapacity = 4)

    /** Files a delete left behind (usually for lack of storage access). */
    val deleteFailures: SharedFlow<List<String>> = _deleteFailures

    fun delete(ids: Collection<Long>, mode: DeleteMode) {
        scope.launch {
            for (id in ids) {
                stopAndJoin(id)
                scheduler.cancel(id)
                notifier.cancel(id)
                val item = repo.get(id) ?: continue
                val modeText = str(
                    when (mode) {
                        DeleteMode.RECORD -> Res.string.delete_mode_record
                        DeleteMode.RECORD_AND_FILES -> Res.string.delete_mode_both
                        DeleteMode.FILES -> Res.string.delete_mode_files
                    }
                )
                log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_deleted, modeText, item = item)
                val left = withContext(Dispatchers.IO) {
                    val left = if (mode == DeleteMode.RECORD) {
                        item.partRef?.let { ref -> runCatching { storage.target(item).delete(ref) } }
                        emptyList()
                    } else {
                        storage.deleteFiles(item)
                    }
                    runCatching { deleteTrackFiles(item) }
                    left
                }
                if (left.isNotEmpty()) {
                    log.log(LogLevel.WARN, LogCategory.STORAGE, Res.string.log_delete_failed, left.size, item = item, detail = left.joinToString("\n"))
                    _deleteFailures.tryEmit(left)
                }
                if (mode == DeleteMode.FILES) {
                    repo.update(id) {
                        it.copy(
                            status = DownloadStatus.PAUSED, downloadedBytes = 0, segments = null, partRef = null,
                            fileRef = null, probed = false, errorKind = null, errorMessage = null, finishedAt = 0,
                            checksumActual = null, activeMs = 0,
                        )
                    }
                }
            }
            if (mode != DeleteMode.FILES) repo.delete(ids)
            pump()
        }
    }

    fun setSpeedLimit(id: Long, bytesPerSecond: Long) {
        repo.update(id) { it.copy(speedLimit = bytesPerSecond) }
        running[id]?.throttle?.bytesPerSecond = bytesPerSecond
    }

    /** Carries the cookie and browser identity of a check passed in the in-app browser over to the download and resumes it. */
    suspend fun applyVerification(id: Long, cookies: String, userAgent: String) {
        val item = repo.update(id) {
            it.copy(
                options = it.options.copy(
                    cookies = mergeCookies(it.options.cookies, cookies),
                    userAgent = userAgent.ifBlank { it.options.userAgent },
                ),
            )
        } ?: return
        log.log(LogLevel.INFO, LogCategory.HTTP, Res.string.log_verified, item = item)
        running[id]?.let { r ->
            r.stopReason = StopReason.USER_PAUSE
            r.job.cancelAndJoin()
        }
        resume(listOf(id))
    }

    private fun mergeCookies(old: String?, new: String): String {
        val map = LinkedHashMap<String, String>()
        for (part in listOf(old.orEmpty(), new).flatMap { it.split(';') }) {
            val p = part.trim()
            if (p.contains('=')) map[p.substringBefore('=').trim()] = p.substringAfter('=').trim()
        }
        return map.entries.joinToString("; ") { "${it.key}=${it.value}" }
    }

    fun setConnections(id: Long, connections: Int) {
        repo.update(id) { it.copy(connections = connections.coerceIn(1, 32)) }
    }

    /**
     * Replaces an expired link with a new one. The new link is verified to point to the same file by size
     * and ETag; with [force] on, a mismatch restarts the download from the start with the new link.
     */
    suspend fun refreshLink(id: Long, newUrl: String, force: Boolean = false): RefreshResult {
        val item = repo.get(id) ?: return RefreshResult.Error("not found")
        val probe = try {
            Prober(client).probe(newUrl, item.options)
        } catch (e: DownloadError) {
            log.log(LogLevel.WARN, LogCategory.HTTP, Res.string.log_link_refresh_failed, item = item, detail = e.message)
            return RefreshResult.Error(e.message ?: e.javaClass.simpleName)
        }
        val sizeMismatch = item.totalBytes > 0 && probe.contentLength >= 0 && probe.contentLength != item.totalBytes
        val etagMismatch = Http.isStrongEtag(item.etag) && Http.isStrongEtag(probe.etag) && item.etag != probe.etag
        if (!force && sizeMismatch) return RefreshResult.SizeMismatch(item.totalBytes, probe.contentLength)
        if (!force && etagMismatch) return RefreshResult.FileChanged
        stopAndJoin(id)
        if (sizeMismatch || etagMismatch) {
            log.log(LogLevel.WARN, LogCategory.QUEUE, Res.string.log_link_refreshed_restart, item = item, detail = newUrl)
            repo.update(id) { it.copy(url = newUrl) }
            restart(listOf(id))
            return RefreshResult.Ok
        }
        repo.update(id) {
            it.copy(
                url = newUrl, finalUrl = probe.finalUrl, etag = probe.etag, lastModified = probe.lastModified,
                resumeSupport = probe.resumeSupport, status = DownloadStatus.QUEUED, errorKind = null, errorMessage = null,
            )
        }
        log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_link_refreshed, item = item, detail = newUrl)
        pump()
        return RefreshResult.Ok
    }

    /** Computes and stores the finished file's checksum. */
    suspend fun verifyChecksum(id: Long, type: ChecksumType, expected: String?): String? {
        val item = repo.get(id) ?: return null
        val ref = item.fileRef ?: return null
        val actual = withContext(Dispatchers.IO) {
            runCatching { Checksums.compute(storage.target(item).openInput(ref), type) }.getOrNull()
        } ?: return null
        if (!expected.isNullOrBlank()) {
            val ok = Checksums.matches(expected, actual)
            log.log(
                if (ok) LogLevel.INFO else LogLevel.ERROR, LogCategory.STORAGE,
                if (ok) Res.string.log_checksum_ok else Res.string.log_checksum_bad, type.algorithm, item = item, detail = actual,
            )
        }
        repo.update(id) {
            val mismatch = !expected.isNullOrBlank() && !Checksums.matches(expected, actual)
            it.copy(
                checksumType = type, checksumExpected = expected?.trim()?.ifBlank { null }, checksumActual = actual,
                errorKind = if (mismatch) ErrorKind.CHECKSUM_MISMATCH else it.errorKind.takeIf { k -> k != ErrorKind.CHECKSUM_MISMATCH },
            )
        }
        return actual
    }

    fun onScheduleFired(id: Long) {
        repo.update(id) { if (it.status == DownloadStatus.SCHEDULED) it.copy(status = DownloadStatus.QUEUED) else it }
        pump()
    }

    fun rescheduleAlarms() {
        repo.items.value.filter { it.status == DownloadStatus.SCHEDULED }.forEach {
            if (it.scheduledAt <= System.currentTimeMillis()) onScheduleFired(it.id) else scheduler.schedule(it.id, it.scheduledAt)
        }
    }

    /** The Android 15+ foreground service time ran out: pause safely. */
    fun onSystemTimeout() {
        log.log(LogLevel.WARN, LogCategory.SYSTEM, Res.string.log_system_timeout)
        stopAllRunning(StopReason.SYSTEM_TIMEOUT)
        notifier.resumeNeeded(timeout = true)
    }

    /** The service couldn't go to the foreground: the process may be killed at any time, so pause downloads safely. */
    fun onForegroundDenied() {
        log.log(LogLevel.ERROR, LogCategory.SYSTEM, Res.string.log_fg_denied)
        stopAllRunning(StopReason.BACKGROUND)
        notifier.resumeNeeded(timeout = false)
    }

    private fun stopAllRunning(reason: StopReason) {
        running.values.forEach {
            it.stopReason = reason
            it.job.cancel()
        }
    }

    private suspend fun stopAndJoin(id: Long) {
        val r = running[id] ?: return
        r.stopReason = StopReason.DISCARD
        r.job.cancel()
        r.job.join()
    }

    private fun pump() {
        scope.launch {
            pumpLock.withLock {
                val max = prefs.current.maxConcurrent.coerceAtLeast(1)
                val queued = repo.items.value
                    .filter { it.status == DownloadStatus.QUEUED && !running.containsKey(it.id) }
                    .sortedBy { it.createdAt }
                val launched = mutableListOf<Running>()
                var slots = max - running.size
                for (item in queued) {
                    if (slots <= 0) break
                    launched += launchJob(item.id)
                    slots--
                }
                publishActive()
                if (running.isNotEmpty() && !platform.keepAlive()) {
                    log.log(LogLevel.ERROR, LogCategory.SYSTEM, Res.string.log_fg_denied)
                    launched.forEach {
                        it.stopReason = StopReason.BACKGROUND
                        it.job.cancel()
                    }
                    notifier.resumeNeeded(timeout = false)
                }
            }
        }
    }

    private fun launchJob(id: Long): Running {
        val r = Running(id)
        running[id] = r
        r.job = scope.launch(start = CoroutineStart.LAZY) { execute(r) }
        r.job.invokeOnCompletion {
            running.remove(id, r)
            _live.update { it - id }
            publishActive()
            pump()
        }
        r.job.start()
        return r
    }

    private fun publishActive() {
        _activeIds.value = running.keys.toSet()
    }

    private fun setStatus(id: Long, status: DownloadStatus) {
        repo.update(id) { if (it.status == status) it else it.copy(status = status) }
    }

    private fun fail(id: Long, kind: ErrorKind, message: String?) {
        val r = running[id]
        if (r != null) publishLive(r)
        val item = repo.update(id) {
            it.copy(status = DownloadStatus.FAILED, errorKind = kind, errorMessage = message, activeMs = r?.activeMs() ?: it.activeMs)
        } ?: return
        log.log(
            LogLevel.ERROR, kind.logCategory(), Res.string.log_failed, str(errorText(kind)),
            item = item, detail = message,
        )
        stats.fileFinished(item, completed = false)
        notifier.failed(item)
    }

    private suspend fun execute(r: Running) {
        val id = r.id
        var attempt = 0
        try {
            while (true) {
                try {
                    runOnce(r)
                    return
                } catch (e: DownloadError.Network) {
                    attempt++
                    if (attempt > prefs.current.autoRetries) {
                        fail(id, ErrorKind.NETWORK, e.message)
                        return
                    }
                    val item = repo.update(id) { it.copy(status = DownloadStatus.CONNECTING, errorMessage = e.message) }
                    val wait = maxOf(min(60_000L, 2_000L shl min(attempt - 1, 5)), e.retryAfterMs.coerceAtMost(MAX_RETRY_AFTER_MS))
                    log.log(
                        LogLevel.WARN, if (e.httpCode > 0) LogCategory.HTTP else LogCategory.NETWORK,
                        Res.string.log_retry, log.duration(wait / 1000), attempt, prefs.current.autoRetries,
                        item = item, detail = e.message,
                    )
                    awaitNetwork(r)
                    delay(wait)
                }
            }
        } catch (e: CancellationException) {
            withContext(NonCancellable) { onStopped(r) }
            throw e
        } catch (e: DownloadError.Challenge) {
            fail(id, ErrorKind.CHALLENGE, e.message)
        } catch (e: DownloadError.Http) {
            fail(id, if (e.linkExpired) ErrorKind.LINK_EXPIRED else ErrorKind.HTTP, e.message)
        } catch (e: DownloadError.FileChanged) {
            fail(id, ErrorKind.FILE_CHANGED, e.message)
        } catch (e: DownloadError.ResumeUnsupported) {
            fail(id, ErrorKind.RESUME_UNSUPPORTED, e.message)
        } catch (e: DownloadError.Storage) {
            fail(id, ErrorKind.STORAGE, e.message)
        } catch (e: DownloadError) {
            fail(id, ErrorKind.UNKNOWN, e.message)
        } catch (e: IOException) {
            fail(id, ErrorKind.STORAGE, e.message ?: e.javaClass.simpleName)
        } catch (e: SecurityException) {
            fail(id, ErrorKind.STORAGE, e.message ?: e.javaClass.simpleName)
        } catch (e: Exception) {
            fail(id, ErrorKind.UNKNOWN, e.message ?: e.javaClass.simpleName)
        }
    }

    private fun onStopped(r: Running) {
        val kind = when (r.stopReason) {
            StopReason.DISCARD -> return
            StopReason.SYSTEM_TIMEOUT -> ErrorKind.SYSTEM_TIMEOUT
            StopReason.BACKGROUND -> ErrorKind.BACKGROUND_RESTRICTED
            StopReason.USER_PAUSE, null -> null
        }
        publishLive(r)
        stats.flush()
        val item = repo.update(r.id) { it.copy(status = DownloadStatus.PAUSED, errorKind = kind, errorMessage = null, activeMs = r.activeMs()) }
        when (r.stopReason) {
            StopReason.SYSTEM_TIMEOUT -> log.log(LogLevel.WARN, LogCategory.SYSTEM, Res.string.log_paused_timeout, item = item)
            StopReason.BACKGROUND -> log.log(LogLevel.WARN, LogCategory.SYSTEM, Res.string.log_paused_background, item = item)
            else -> log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_paused_user, item = item)
        }
    }

    private suspend fun runOnce(r: Running) {
        val id = r.id
        var item = repo.get(id) ?: return
        r.baseActiveMs = maxOf(item.activeMs, r.activeMs())
        r.sessionStart = 0
        setStatus(id, DownloadStatus.CONNECTING)
        if (item.downloadedBytes > 0) log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_resumed_at, log.bytes(item.downloadedBytes), item = item)
        else log.log(LogLevel.INFO, LogCategory.QUEUE, Res.string.log_started, item = item)
        awaitNetwork(r)

        if (!item.probed) {
            val p = try {
                Prober(client).probe(item.url, item.options).also(::rememberBounded)
            } catch (e: DownloadError) {
                log.log(LogLevel.WARN, LogCategory.PROBE, Res.string.log_probe_failed, item = item, detail = e.message)
                throw e
            }
            logProbe(item, p)
            p.userAgent?.let { log.log(LogLevel.WARN, LogCategory.PROBE, Res.string.log_neutral_user_agent, it, item = item) }
            if (p.droppedReferer) log.log(LogLevel.WARN, LogCategory.PROBE, Res.string.log_dropped_referer, item = item, detail = item.options.referer)
            item = repo.update(id) {
                val options = if (p.droppedReferer) it.options.copy(referer = null) else it.options
                it.copy(
                    options = p.userAgent?.let { ua -> options.copy(userAgent = ua) } ?: options,
                    finalUrl = p.finalUrl, totalBytes = p.contentLength, resumeSupport = p.resumeSupport,
                    etag = p.etag, lastModified = p.lastModified, mimeType = p.mimeType ?: it.mimeType,
                    fileName = if (it.userNamed) it.fileName else p.fileName, probed = true,
                )
            } ?: return
        }

        val stream = if (mayBeStream(item)) {
            Hls.loadStream(client, item.finalUrl ?: item.url, item.options, platform.ffmpeg != null, item.stream ?: StreamChoice())
        } else {
            null
        }
        if (stream != null) {
            val fresh = HlsProgress.decodeAll(item.segments) == null
            item = repo.update(id) {
                it.copy(
                    mimeType = if (stream.dash) Dash.MIME else Hls.MIME, resumeSupport = ResumeSupport.SUPPORTED,
                    fileName = if (it.partRef == null) streamFileName(it.fileName, stream.extension) else it.fileName,
                    totalBytes = if (fresh) -1 else it.totalBytes,
                )
            } ?: return
            log.log(
                LogLevel.INFO, LogCategory.PROBE, if (stream.dash) Res.string.log_dash_detected else Res.string.log_stream_detected,
                stream.video.media.segments.size, log.duration(stream.video.media.duration.toLong()), stream.extension.uppercase(), item = item,
            )
        }

        val policy = prefs.current.conflictPolicy
        val existingPart = item.partRef
        if (existingPart == null || !storage.target(item).exists(existingPart)) {
            val sub = item.subDir ?: if (item.categorySubfolder) storage.categoryFolder(item.category) else null
            val prepared = withContext(Dispatchers.IO) { storage.target(item.copy(subDir = sub)).prepare(item.fileName, policy) }
            log.log(LogLevel.DEBUG, LogCategory.STORAGE, Res.string.log_file_prepared, prepared.name, item = item)
            item = repo.update(id) {
                it.copy(subDir = sub, fileName = prepared.name, partRef = prepared.ref, segments = null, downloadedBytes = 0)
            } ?: return
        }
        val target = storage.target(item)
        val partRef = item.partRef!!

        val total = item.totalBytes
        val sink = withContext(Dispatchers.IO) {
            target.openSink(partRef, if (stream == null && prefs.current.preallocate && total > 0) total else -1)
        }
        r.throttle.bytesPerSecond = item.speedLimit
        if (stream != null) {
            runStream(r, item, stream, sink)
            return
        }
        val spec = DownloadSpec(
            url = item.url,
            options = item.options,
            totalLength = total,
            resumeSupport = item.resumeSupport,
            etag = item.etag,
            lastModified = item.lastModified,
            connections = item.connections.coerceIn(1, 32).coerceAtMost(knownLimit(item.finalUrl ?: item.url) ?: 32),
            boundedChunk = if (hostOf(item.finalUrl ?: item.url)?.let(prefs::hostBounded) == true) BOUNDED_CHUNK else 0,
        )
        if (spec.boundedChunk > 0) log.log(LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_bounded_ranges, log.bytes(BOUNDED_CHUNK), item = item)
        val downloader = SegmentedDownloader(
            client = client,
            spec = spec,
            initialSegments = item.segmentStates,
            sink = sink,
            throttles = listOf(r.throttle, globalThrottle),
            networkGate = { awaitNetwork(r) },
            onCheckpoint = { segs ->
                val known = r.downloader?.totalBytes ?: total
                repo.update(id) {
                    it.copy(
                        segments = SegmentState.encodeAll(segs),
                        downloadedBytes = segs.sumOf { s -> s.downloaded },
                        totalBytes = if (known > 0) known else it.totalBytes,
                        activeMs = r.activeMs(),
                    )
                }
            },
            restartIfNotResumable = prefs.current.restartNonResumable,
            onEvent = { onEngineEvent(item, it) },
        )
        log.log(LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_connections, spec.connections, item = item)
        r.downloader = downloader
        r.meter.reset()
        r.slowdown.reset()
        r.url = item.url
        r.lastDownloaded = downloader.downloadedBytes
        r.sessionStart = System.currentTimeMillis()
        setStatus(id, DownloadStatus.DOWNLOADING)
        val ticker = scope.launch {
            while (isActive) {
                publishLive(r)
                delay(500)
            }
        }
        try {
            sink.use { downloader.run() }
        } finally {
            ticker.cancel()
        }
        finish(r, item, downloader, target, partRef)
    }

    /**
     * HLS or DASH stream: each track's segments join in order in its own file; progress is stored per track as "hls:segments:bytes".
     * If audio comes separately, tracks download in parallel and are merged into one MP4 file with ffmpeg.
     */
    private suspend fun runStream(r: Running, item: DownloadItem, stream: HlsStream, sink: RandomAccessSink) {
        val id = r.id
        val partRef = item.partRef!!
        val tracks = stream.tracks
        val saved = HlsProgress.decodeAll(item.segments)?.takeIf { it.size == tracks.size }
        val progress = Array(tracks.size) { saved?.get(it) ?: HlsProgress(0, 0) }
        val order = streamOrders.remove(id)
        streamViews.remove(id)
        val trackFiles = if (stream.needsMux) tracks.indices.map { trackFile(partRef, id, it) } else emptyList()
        val sinks = if (stream.needsMux) {
            withContext(Dispatchers.IO) {
                sink.close()
                trackFiles.map { f -> f.parentFile?.mkdirs(); FileChannelSink.open(f, -1) }
            }
        } else {
            listOf(sink)
        }
        val connections = item.connections.coerceIn(1, 16)
        val playlist = item.finalUrl ?: item.url
        val maxGate = (connections * tracks.size).coerceAtMost(32)
        val gateFor = { url: String -> rateGate(url, playlist, maxGate) }
        val gate = gateFor(stream.video.media.segments.firstOrNull()?.url ?: playlist)
        val downloaders = tracks.mapIndexed { i, track ->
            HlsDownloader(
                client = client,
                media = track.media,
                options = item.options,
                connections = connections,
                gate = gate,
                gateFor = gateFor,
                sink = sinks[i],
                segmentDir = segmentDir(partRef, id, i),
                resume = saved?.get(i),
                retry = when {
                    order == null -> null
                    order.merge -> emptySet()
                    else -> order.retry[i].orEmpty()
                },
                throttles = listOf(r.throttle, globalThrottle),
                networkGate = { awaitNetwork(r) },
                onCheckpoint = { p ->
                    val estimate = r.downloader?.totalBytes ?: -1
                    val all = synchronized(progress) {
                        progress[i] = p
                        progress.toList()
                    }
                    repo.update(id) {
                        it.copy(
                            segments = HlsProgress.encodeAll(all),
                            downloadedBytes = r.stream?.downloaders?.sumOf { d -> d.savedBytes } ?: all.sumOf { s -> s.bytes },
                            totalBytes = if (estimate > 0) estimate else it.totalBytes, activeMs = r.activeMs(),
                        )
                    }
                },
                onEvent = { onEngineEvent(item, it) },
            )
        }
        val downloader = if (downloaders.size == 1) downloaders.single() else CombinedDownloader(downloaders)
        log.log(LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_connections, minOf(connections, gate.limit), item = item)
        gate.waitingMs().takeIf { it > 0 }?.let {
            log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_request_wait, log.duration(it / 1000), item = item)
        }
        r.downloader = downloader
        r.stream = StreamTracks(stream, downloaders)
        r.meter.reset()
        r.slowdown.reset()
        r.url = item.url
        r.lastDownloaded = downloader.downloadedBytes
        r.sessionStart = System.currentTimeMillis()
        setStatus(id, DownloadStatus.DOWNLOADING)
        val ticker = scope.launch {
            while (isActive) {
                publishLive(r)
                delay(500)
            }
        }
        try {
            val missing = coroutineScope { downloaders.map { d -> async { d.download() } }.awaitAll() }.sum()
            if (missing > 0 && order?.merge != true) {
                streamViews[id] = StreamTracks(stream, downloaders)
                publishLive(r)
                val waiting = repo.update(id) {
                    it.copy(status = DownloadStatus.REVIEW, errorKind = null, errorMessage = null, activeMs = r.activeMs())
                } ?: return
                log.log(LogLevel.WARN, LogCategory.HTTP, Res.string.log_stream_review, missing, item = waiting)
                notifier.reviewNeeded(waiting, missing)
                return
            }
            val direct = File(partRef).let { it.isAbsolute && it.isFile }
            r.merge = MergeTracker(
                stages = buildList {
                    add(MergeStage.JOINING)
                    if (stream.needsMux) {
                        add(MergeStage.MUXING)
                        if (prefs.current.webReadyVideo) add(MergeStage.FINALIZING)
                        if (!direct) add(MergeStage.SAVING)
                    }
                },
                audioTracks = stream.audio.size, subtitles = if (stream.needsMux) stream.subtitles.size else 0,
            )
            setStatus(id, DownloadStatus.MERGING)
            downloaders.forEach { it.merge() }
        } finally {
            ticker.cancel()
            withContext(NonCancellable + Dispatchers.IO) { sinks.forEach { runCatching { it.close() } } }
        }
        val merged = if (stream.needsMux) mux(r, item, stream, trackFiles, partRef) else null
        val target = storage.target(item)
        finish(r, item, downloader, target, partRef, merged)
    }

    /**
     * The request gate of a segment server. The key is the domain: bans are per domain, and segment servers fall under the
     * same ban even if their subdomain changes from episode to episode. Without a record, the rate learned for the playlist
     * server is used; its ban doesn't carry over to other domains.
     */
    private fun rateGate(segmentUrl: String, playlistUrl: String, connections: Int): RateGate {
        val zone = hostOf(segmentUrl)?.let(::zoneOf) ?: return RateGate(connections)
        return synchronized(rateGates) {
            rateGates.getOrPut(zone) {
                val initial = RateGate.Limits.decode(prefs.hostRate(zone))
                    ?: hostOf(playlistUrl)?.let { RateGate.Limits.decode(prefs.hostRate(it))?.copy(bannedUntil = 0) }
                RateGate(connections, initial = initial?.aged()) { prefs.setHostRate(zone, it.encode()) }
            }
        }
    }

    /** Logs a speed drop, with its cause when the stream's state reveals it. */
    private fun logSlowdown(r: Running, peak: Long, current: Long) {
        val item = repo.get(r.id)
        val tracks = r.stream
        if (tracks == null) {
            log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_slowdown, log.bytes(peak), log.bytes(current), item = item)
            return
        }
        val states = tracks.downloaders.map { it.diagnosis() }
        val names = tracks.stream.tracks.mapIndexed { i, t -> if (i == 0) "Video" else "Audio (${t.name})" }
        val mirrors = states.flatMap { it.mirrors }.groupBy({ it.first }, { it.second }).mapValues { (_, w) -> w.max() }
        val banned = mirrors.filterValues { it > 0 }
        val interval = states.maxOf { it.intervalMs }
        val detail = buildList {
            states.forEachIndexed { i, d ->
                add("${names[i]}: ${d.remaining} segments left · average segment ${log.bytes(d.averageSegment)} · ${d.active} connections")
            }
            if (mirrors.size > 1) {
                add("Mirrors: " + mirrors.entries.joinToString(", ") { (h, w) -> if (w > 0) "$h (banned, ${log.duration(w / 1000)})" else h })
            }
            if (interval > 0) add("At least ${"%.1f".format(interval / 1000.0)} s between requests")
        }.joinToString("\n")
        val left = states.mapIndexedNotNull { i, d -> if (d.remaining > 0) i else null }
        val smallOnly = left.isNotEmpty() && 0 !in left && left.all { states[it].averageSegment in 1 until 512 * 1024 }
        when {
            smallOnly -> log.log(
                LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_slowdown_small_parts,
                log.bytes(peak), log.bytes(current), left.sumOf { states[it].remaining },
                log.bytes(left.map { states[it].averageSegment }.average().toLong()), item = item, detail = detail,
            )
            banned.isNotEmpty() && banned.size < mirrors.size -> log.log(
                LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_slowdown_mirrors,
                log.bytes(peak), log.bytes(current), banned.size, mirrors.size - banned.size, item = item, detail = detail,
            )
            interval >= 500 -> log.log(
                LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_slowdown_interval,
                log.bytes(peak), log.bytes(current), "%.1f".format(interval / 1000.0), item = item, detail = detail,
            )
            else -> log.log(
                LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_slowdown,
                log.bytes(peak), log.bytes(current), item = item, detail = detail,
            )
        }
    }

    /** The server's domain: a.b.example.com → example.com, x.example.co.uk → example.co.uk. */
    private fun zoneOf(host: String): String {
        val labels = host.split('.')
        if (labels.size <= 2 || host.all { it.isDigit() || it == '.' }) return host
        val two = labels[labels.size - 1].length == 2 && labels[labels.size - 2].length <= 3
        return labels.takeLast(if (two && labels.size > 3) 3 else if (two) labels.size else 2).joinToString(".")
    }

    private fun hostOf(url: String): String? = runCatching { java.net.URI(url).host }.getOrNull()

    /** The most connections the server allowed before; null if unknown. */
    private fun knownLimit(url: String): Int? = hostOf(url)?.let { prefs.hostConnections(it) }?.takeIf { it > 0 }

    private fun rememberLimit(url: String, limit: Int) {
        val host = hostOf(url) ?: return
        if (limit <= 0) return
        val old = prefs.hostConnections(host)
        prefs.setHostConnections(host, if (old > 0) minOf(old, limit) else limit)
    }

    /** Files of the separate tracks: next to the .part file, or in the cache if that isn't a file. */
    private fun trackFile(partRef: String, id: Long, index: Int): File {
        val part = File(partRef)
        return if (part.isAbsolute && part.parentFile?.isDirectory == true) File(part.parentFile, "${part.name}.t$index")
        else File(platform.cacheDir, "hls/$id.t$index")
    }

    /** Folder where stream segments wait until merged: next to the .part file, or in the cache if that isn't a file. */
    private fun segmentDir(partRef: String, id: Long, index: Int): File {
        val part = File(partRef)
        return if (part.isAbsolute && part.parentFile?.isDirectory == true) File(part.parentFile, "${part.name}.s$index")
        else File(platform.cacheDir, "hls/$id.s$index")
    }

    private fun deleteTrackFiles(item: DownloadItem) {
        streamViews.remove(item.id)
        val partRef = item.partRef ?: return
        for (i in 0 until 16) {
            val dir = segmentDir(partRef, item.id, i)
            if (!dir.exists()) break
            dir.deleteRecursively()
        }
        for (i in 0 until 16) {
            val f = trackFile(partRef, item.id, i)
            if (!f.exists()) break
            f.delete()
        }
        for (i in item.stream?.subtitles.orEmpty().indices) {
            subtitleFile(partRef, item.id, i, item.stream!!.subtitles[i].url).delete()
        }
    }

    /** Returns the size of the merged file. */
    private suspend fun mux(r: Running, item: DownloadItem, stream: HlsStream, files: List<File>, partRef: String): Long {
        val ffmpeg = platform.ffmpeg ?: throw DownloadError.Unknown("ffmpeg is needed for streams with separate audio and video")
        setStatus(r.id, DownloadStatus.MERGING)
        val subtitles = fetchSubtitles(item, stream, partRef)
        if (subtitles.isEmpty()) log.log(LogLevel.INFO, LogCategory.STORAGE, Res.string.log_merging, stream.audio.size, item = item)
        else log.log(LogLevel.INFO, LogCategory.STORAGE, Res.string.log_merging_subtitles, stream.audio.size, subtitles.size, item = item)
        val audio = stream.audio.mapIndexed { i, t -> Ffmpeg.Input(files[i + 1], t.name, t.language) }
        val part = File(partRef)
        val direct = part.isAbsolute && part.isFile
        val output = if (direct) part else File(platform.cacheDir, "hls/${item.id}.mp4")
        val tracker = r.merge
        tracker?.enter(MergeStage.MUXING, (stream.video.media.duration * 1000).toLong())
        val webReady = tracker?.stages?.contains(MergeStage.FINALIZING) ?: prefs.current.webReadyVideo
        val muxed = if (webReady) File(output.path + ".mux.mp4") else output
        val ticker = scope.launch {
            while (isActive) {
                publishLive(r)
                delay(500)
            }
        }
        try {
            Ffmpeg.mux(ffmpeg, files[0], audio, muxed, subtitles) { p ->
                tracker?.done = (p.seconds * 1000).toLong()
                tracker?.outputBytes = p.bytes
                tracker?.factor = p.speed
            }
            if (webReady) moveIndexToFront(muxed, output, tracker)
            val size = output.length()
            if (!direct) copyMerged(output, item, partRef, tracker)
            withContext(Dispatchers.IO) { (files + subtitles.map { it.file }).forEach { it.delete() } }
            repo.update(r.id) { it.copy(segments = null) }
            return size
        } finally {
            ticker.cancel()
            if (muxed != output) withContext(NonCancellable + Dispatchers.IO) { muxed.delete() }
        }
    }

    /** Writes [muxed] to [output] with the MP4 index in front, so it can play over the web before it fully loads. */
    private suspend fun moveIndexToFront(muxed: File, output: File, tracker: MergeTracker?) = withContext(Dispatchers.IO) {
        tracker?.enter(MergeStage.FINALIZING, muxed.length())
        val moved = try {
            Mp4Faststart.rewrite(muxed, output, { tracker?.done = it })
        } catch (e: IOException) {
            throw DownloadError.Storage(e.message ?: e.javaClass.simpleName, e)
        }
        if (!moved) muxed.copyTo(output, overwrite = true)
    }

    private suspend fun copyMerged(output: File, item: DownloadItem, partRef: String, tracker: MergeTracker?) = withContext(Dispatchers.IO) {
        tracker?.enter(MergeStage.SAVING, output.length())
        storage.target(item).openSink(partRef, -1).use { out ->
            out.truncate(0)
            output.inputStream().use { input ->
                val buf = ByteArray(1 shl 20)
                var pos = 0L
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    out.write(pos, java.nio.ByteBuffer.wrap(buf, 0, n))
                    pos += n
                    tracker?.done = pos
                }
            }
        }
        output.delete()
    }

    /** Downloads the subtitles to embed next to the tracks; a subtitle that fails is skipped and logged. */
    private suspend fun fetchSubtitles(item: DownloadItem, stream: HlsStream, partRef: String): List<Ffmpeg.Input> =
        stream.subtitles.mapIndexedNotNull { i, s ->
            val file = subtitleFile(partRef, item.id, i, s.url)
            try {
                withContext(Dispatchers.IO) {
                    val body = fetchBytes(s.url, item.options)
                    file.parentFile?.mkdirs()
                    val text = body.toString(Charsets.UTF_8)
                    if (Hls.isPlaylist(text)) {
                        val media = Hls.parse(text, s.url) as? HlsMedia ?: throw IOException("Subtitle playlist has no segments")
                        file.writeText(joinWebVtt(media.segments.map { fetchBytes(it.url, item.options).toString(Charsets.UTF_8) }))
                    } else {
                        file.writeBytes(body)
                    }
                }
                Ffmpeg.Input(file, s.label, s.language)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                log.log(LogLevel.WARN, LogCategory.STORAGE, Res.string.log_subtitle_failed, s.label ?: s.url, item = item, detail = e.message)
                null
            }
        }

    private suspend fun fetchBytes(url: String, options: RequestOptions): ByteArray =
        client.newCall(Http.requestBuilder(url, options).build()).await().use { resp ->
            if (!resp.isSuccessful) throw IOException(Http.describe(resp))
            resp.body.bytes()
        }

    /** One WebVTT file from an HLS subtitle playlist's segments: the first header, then every segment's cues. */
    private fun joinWebVtt(parts: List<String>): String = buildString {
        parts.forEachIndexed { i, raw ->
            val text = raw.removePrefix("\uFEFF").replace("\r\n", "\n")
            if (i == 0) {
                append(text.trimEnd()).append("\n\n")
            } else {
                val cues = text.indexOf("\n\n").let { if (it < 0) "" else text.substring(it + 2) }
                append(cues.trim()).append("\n\n")
            }
        }
    }

    private fun subtitleFile(partRef: String, id: Long, index: Int, url: String): File {
        val ext = if (url.substringBefore('?').lowercase().endsWith(".srt")) "srt" else "vtt"
        val part = File(partRef)
        return if (part.isAbsolute && part.parentFile?.isDirectory == true) File(part.parentFile, "${part.name}.sub$index.$ext")
        else File(platform.cacheDir, "hls/$id.sub$index.$ext")
    }

    private fun mayBeStream(item: DownloadItem): Boolean {
        val mime = item.mimeType?.lowercase()
        val url = item.finalUrl ?: item.url
        if (HlsProgress.decodeAll(item.segments) != null || Hls.looksLikeHls(url, mime) || Dash.looksLikeDash(url, mime)) return true
        // Playlists are often served with a ".txt" or no extension, as text or binary; the start of small files is checked.
        val small = item.totalBytes in 0..(8L shl 20) || item.totalBytes < 0
        return small && (mime == null || mime.startsWith("text/") || mime.contains("octet-stream") || mime.contains("json") || mime.contains("xml"))
    }

    private fun streamFileName(name: String, ext: String): String {
        val dot = name.lastIndexOf('.')
        val base = if (dot > 0) name.substring(0, dot) else name
        return "${base.ifBlank { "video" }}.$ext"
    }

    private suspend fun finish(r: Running, started: DownloadItem, downloader: Downloader, target: DownloadTarget, partRef: String, size: Long? = null) {
        val id = r.id
        var item = started
        val policy = prefs.current.conflictPolicy
        publishLive(r)
        val active = r.activeMs()
        r.baseActiveMs = active
        r.sessionStart = 0

        val finalTotal = size ?: downloader.totalBytes.takeIf { it >= 0 } ?: downloader.downloadedBytes
        item = repo.update(id) { it.copy(totalBytes = finalTotal, downloadedBytes = finalTotal, activeMs = active) } ?: return
        val checksumType = item.checksumType
        val expected = item.checksumExpected
        var actual: String? = null
        if (checksumType != null && !expected.isNullOrBlank()) {
            setStatus(id, DownloadStatus.VERIFYING)
            actual = withContext(Dispatchers.IO) { Checksums.compute(target.openInput(partRef), checksumType) }
        }
        val done = withContext(NonCancellable + Dispatchers.IO) { target.finish(partRef, item.fileName, policy) }
        val mismatch = actual != null && !Checksums.matches(expected!!, actual)
        val completed = repo.update(id) {
            it.copy(
                status = DownloadStatus.COMPLETED, fileName = done.name, fileRef = done.ref, partRef = null,
                checksumActual = actual, errorKind = if (mismatch) ErrorKind.CHECKSUM_MISMATCH else null,
                errorMessage = null, finishedAt = System.currentTimeMillis(),
            )
        } ?: return
        val seconds = (active / 1000).coerceAtLeast(1)
        log.log(
            LogLevel.INFO, LogCategory.QUEUE, Res.string.log_completed,
            log.bytes(finalTotal), log.duration(seconds), log.bytes(finalTotal / seconds), item = completed,
        )
        if (actual != null) {
            log.log(
                if (mismatch) LogLevel.ERROR else LogLevel.INFO, LogCategory.STORAGE,
                if (mismatch) Res.string.log_checksum_bad else Res.string.log_checksum_ok, checksumType!!.algorithm,
                item = completed, detail = actual,
            )
        }
        stats.fileFinished(completed, completed = true)
        notifier.completed(completed)
    }

    private suspend fun awaitNetwork(r: Running) {
        val id = r.id
        val item = repo.get(id) ?: return
        fun rule(s: Settings) = item.allowedNetworks?.let { NetworkRule(item.avoidMetered, it) }
            ?: s.networkRule.let { if (item.avoidMetered) it.copy(avoidMetered = true) else it }
        if (network.state.value.allows(rule(prefs.current))) return
        setStatus(id, DownloadStatus.WAITING_NETWORK)
        val waiting = repo.get(id)
        log.log(
            LogLevel.WARN, LogCategory.NETWORK,
            if (network.state.value.connected) Res.string.log_waiting_wifi else Res.string.log_waiting_network, item = waiting,
        )
        combine(network.state, prefs.settings) { n, s -> n.allows(rule(s)) }.first { it }
        log.log(LogLevel.INFO, LogCategory.NETWORK, Res.string.log_network_back, item = waiting)
        repo.update(id) {
            if (it.status != DownloadStatus.WAITING_NETWORK) it
            else it.copy(status = if (r.downloader != null) DownloadStatus.DOWNLOADING else DownloadStatus.CONNECTING)
        }
    }

    private fun logProbe(item: DownloadItem, p: ProbeResult) {
        val size = if (p.contentLength >= 0) log.bytes(p.contentLength) else str(Res.string.size_unknown)
        val multi = when {
            p.supportsSegmentation -> str(Res.string.log_multi)
            p.resumeSupport != ResumeSupport.SUPPORTED -> str(Res.string.log_single_range)
            !p.sizeKnown -> str(Res.string.log_single_size)
            else -> str(Res.string.log_single_encoded)
        }
        val detail = buildString {
            if (p.finalUrl != p.requestUrl) appendLine(str(Res.string.log_probe_redirect, p.finalUrl))
            appendLine("MIME: ${p.mimeType ?: "—"}")
            appendLine("ETag: ${if (p.etag != null) "✓" else "—"} · Last-Modified: ${p.lastModified ?: "—"}")
            append("Range: ${p.resumeSupport.name}")
            p.contentEncoding?.let { append(" · Content-Encoding: $it") }
        }
        log.log(LogLevel.INFO, LogCategory.PROBE, Res.string.log_probe, p.httpCode, size, multi, item = item, detail = detail)
    }

    private fun onEngineEvent(item: DownloadItem, e: EngineEvent) {
        when (e) {
            is EngineEvent.ConnectionOpened ->
                log.log(LogLevel.DEBUG, LogCategory.CONNECTION, Res.string.log_conn_opened, log.bytes(e.segment), e.code, item = item)
            is EngineEvent.SegmentSplit ->
                log.log(LogLevel.DEBUG, LogCategory.CONNECTION, Res.string.log_split, log.bytes(e.newSegment), item = item)
            is EngineEvent.ConnectionRefused ->
                log.log(
                    LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_refused, log.duration(e.retryInMs / 1000),
                    item = item, detail = e.message,
                )
            is EngineEvent.ServerLimit -> {
                log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_server_limit, e.limit, item = item)
                if (item.mimeType != Hls.MIME && item.mimeType != Dash.MIME) rememberLimit(item.finalUrl ?: item.url, e.limit)
            }
            is EngineEvent.RangeThrottled -> {
                log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_range_throttled, log.bytes(e.rangedRate), log.bytes(e.plainRate), item = item)
                rememberLimit(item.finalUrl ?: item.url, 1)
            }
            is EngineEvent.SegmentsSkipped ->
                log.log(LogLevel.WARN, LogCategory.HTTP, Res.string.log_stream_skipped, e.count, log.duration(e.seconds.toLong()), item = item)
            is EngineEvent.RequestLimit ->
                log.log(
                    LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_request_limit,
                    "%.1f".format(e.intervalMs / 1000.0), e.connections, log.duration(e.retryInMs / 1000),
                    item = item, detail = e.message,
                )
            is EngineEvent.MirrorLimited ->
                log.log(
                    LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_mirror_limited,
                    e.host, log.duration(e.retryInMs / 1000), e.free.size, item = item,
                    detail = (listOf("Unrestricted mirrors: " + e.free.joinToString(", ")) + e.message).joinToString("\n"),
                )
            is EngineEvent.MirrorRecovered ->
                log.log(LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_mirror_recovered, e.host, item = item)
            is EngineEvent.ChunkShrunk ->
                log.log(LogLevel.INFO, LogCategory.CONNECTION, Res.string.log_chunk_shrunk, log.bytes(e.size), item = item)
            is EngineEvent.SegmentRetry ->
                log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_segment_retry, e.attempt, e.maxAttempts, item = item, detail = e.message)
            EngineEvent.RestartingFromZero ->
                log.log(LogLevel.WARN, LogCategory.CONNECTION, Res.string.log_restart_zero, item = item)
            is EngineEvent.CheckpointFailed ->
                log.log(LogLevel.WARN, LogCategory.STORAGE, Res.string.log_checkpoint_failed, item = item, detail = e.message)
        }
    }

    private fun ErrorKind.logCategory() = when (this) {
        ErrorKind.NETWORK -> LogCategory.NETWORK
        ErrorKind.HTTP, ErrorKind.LINK_EXPIRED, ErrorKind.CHALLENGE -> LogCategory.HTTP
        ErrorKind.STORAGE, ErrorKind.CHECKSUM_MISMATCH -> LogCategory.STORAGE
        ErrorKind.SYSTEM_TIMEOUT, ErrorKind.BACKGROUND_RESTRICTED -> LogCategory.SYSTEM
        ErrorKind.FILE_CHANGED, ErrorKind.RESUME_UNSUPPORTED, ErrorKind.UNKNOWN -> LogCategory.CONNECTION
    }

    private fun formatTime(ms: Long): String =
        java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.MEDIUM, java.text.DateFormat.SHORT).format(java.util.Date(ms))

    private fun publishLive(r: Running) {
        val d = r.downloader ?: return
        val downloaded = d.downloadedBytes
        val total = d.totalBytes
        val speed = r.meter.sample(downloaded)
        val delta = downloaded - r.lastDownloaded
        r.lastDownloaded = downloaded
        stats.addBytes(r.url, delta, speed)
        val history = synchronized(r.history) {
            r.history.addLast(speed)
            while (r.history.size > HISTORY) r.history.removeFirst()
            r.history.toList()
        }
        val infos = d.segmentInfos().sortedBy { it.state.start }
        val now = System.currentTimeMillis()
        val threads = synchronized(r.threadMeters) {
            r.threadMeters.keys.retainAll(infos.map { it.state.start }.toSet())
            infos.map { info ->
                val s = info.state
                val state = when {
                    s.done -> ThreadState.DONE
                    info.connected -> ThreadState.RECEIVING
                    info.active && info.lastError == null -> ThreadState.CONNECTING
                    info.lastError != null -> ThreadState.REFUSED
                    else -> ThreadState.IDLE
                }
                val meter = r.threadMeters.getOrPut(s.start) { SpeedMeter() }
                val sampled = meter.sample(s.downloaded, now)
                ThreadStats(s, if (state == ThreadState.RECEIVING) sampled else 0, state, info.lastError, info.retryAt, info.worker)
            }
        }
        // Slowdowns caused by us, such as a speed limit, a server ban or waiting for a connection, don't count.
        val merge = r.merge
        if (merge?.stage == MergeStage.JOINING) {
            val parts = r.stream?.downloaders?.map { it.mergeProgress() }.orEmpty()
            merge.done = parts.sumOf { it.first }
            merge.total = parts.sumOf { it.second }
        }
        val excluded = merge != null || r.throttle.bytesPerSecond > 0 || globalThrottle.bytesPerSecond > 0 || infos.any { it.lastError != null }
        r.slowdown.sample(speed, now, excluded)?.let { s -> logSlowdown(r, s.peak, s.current) }
        val stats = LiveStats(
            downloaded = downloaded,
            total = total,
            speed = speed,
            eta = if (total > 0) SpeedMeter.eta(total - downloaded, speed) else -1,
            connections = d.connectionCount,
            segments = infos.map { it.state },
            history = history,
            threads = threads,
            serverLimit = d.serverConnectionLimit,
            rangeThrottled = d.rangeThrottled,
            merge = merge?.snapshot(),
        )
        _live.update { it + (r.id to stats) }
    }

    companion object {
        /** The slice asked per request from a server that serves the file only in bounded ranges. */
        const val BOUNDED_CHUNK = 8L shl 20
        const val HISTORY = 120
        const val MAX_RETRY_AFTER_MS = 3_600_000L
    }
}

private object NoSink : RandomAccessSink {
    override fun write(position: Long, buffer: java.nio.ByteBuffer) = Unit
    override fun sync() = Unit
    override fun truncate(size: Long) = Unit
    override fun close() = Unit
}
