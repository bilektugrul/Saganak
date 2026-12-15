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
    private val onEvent: (EngineEvent) -> Unit = {},
) : Downloader {
    private class Seg(start: Long, end: Long, pos: Long) {
        @Volatile var start: Long = start
        @Volatile var end: Long = end
        @Volatile var pos: Long = pos
        @Volatile var active = false
        @Volatile var connected = false
        /** Açık yanıt dosyanın sonuna kadar sürüyor; parçanın sonu büyütülürse aynı akıştan okunmaya devam edilir. */
        @Volatile var streaming = false
        @Volatile var lastError: String? = null
        @Volatile var retryAt = 0L
        @Volatile var worker = -1
        /** Bu parça Range göndermeden, dosyanın başından düz istekle indiriliyor. */
        @Volatile var plain = false
        /** Hız ölçümü: bu bağlantının ilk ve son veri anı ve o arada aldığı baytlar. */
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
    /** Adres bir kez çözümlenir; her parça isteğinde yeniden ayrıştırılmaz. */
    private val httpUrl by lazy { spec.url.toHttpUrl() }
    @Volatile private var refusedAny = false
    @Volatile private var reportedLimit = 0
    private val peakReceiving = AtomicInteger(0)
    /** Gönderilmiş ama yanıt başlığı henüz gelmemiş istekler. */
    private val inFlight = AtomicInteger(0)
    @Volatile private var retryAfterMs = 0L
    @Volatile private var lastDataAt = 0L

    /** Sunucu Range içeren istekleri kısıyor; düz istek tek başına daha hızlı olduğundan yalnızca o sürer. */
    @Volatile private var rangePenalty = false
    /** Sınırlı aralık kipinde istek başına istenen dilim; sunucu sayfa verdikçe küçülür. */
    @Volatile private var chunk = spec.boundedChunk
    private val chunkShrinks = AtomicInteger(0)
    @Volatile private var plainDecided = false
    @Volatile private var plainWorker = -1
    @Volatile private var plainStartedAt = 0L
    /** Aralıklı bağlantılar veri almaya başladığında düz akışın durumu: karşılaştırma aynı zaman aralığında yapılır. */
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

    // --- Gözlem (UI) ---

    override val downloadedBytes: Long get() = downloaded.get()
    override val totalBytes: Long get() = knownTotal
    override val connectionCount: Int get() = activeConnections.get()
    fun segmentsSnapshot(): List<SegmentState> = segments.map { it.state() }
    override fun segmentInfos(): List<SegmentInfo> = segments.map { SegmentInfo(it.state(), it.active, it.connected, it.lastError, it.retryAt, it.worker) }

    /**
     * Sunucu fazladan bağlantıları reddettiyse o anda veri alan bağlantı sayısı (sunucunun sınırı); yoksa 0.
     * Birçok dosya sunucusu aynı istemciye aynı anda yalnızca birkaç bağlantı açtırır.
     */
    override val serverConnectionLimit: Int get() = if (refusedAny) peakReceiving.get() else 0
    override val rangeThrottled: Boolean get() = rangePenalty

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
                onEvent(EngineEvent.CheckpointFailed(e.message ?: e.javaClass.simpleName))
                return
            }
            segmentsSnapshot()
        }
        runCatching { onCheckpoint(snapshot) }
    }

    private fun nextWork(worker: Int): Seg? = synchronized(stateLock) {
        if (rangePenalty && worker != plainWorker) return null
        // Önce bitmeye en yakın sahipsiz parça: yarım kalmış parçalar uzun süre beklemez.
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

    /** Sunucunun izin verdiği kadar bağlantı veri alıyor. */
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
            // Reddedilen bağlantı parçasını bırakır; veri alan bir bağlantı bitince onu devralabilir.
            if (refused) {
                refusals++
                // Sınır doluyken reddedilen bağlantı fazladandır ve kapanır; işini veri alan bağlantılar devralır.
                // Sınırın altındayken gelen ret çoğunlukla sunucunun biten isteği henüz bırakmamasıdır: kısa süre
                // sonra yeniden denenir. Kimse veri almıyorsa sunucunun istediği kadar beklenir.
                if (limitFull() || (activeConnections.get() > 0 && refusals > LAG_RETRIES)) {
                    seg.lastError = null
                    absorbIdle()
                    return
                }
                val othersBusy = activeConnections.get() > 0 || inFlight.get() > 0
                val wait = if (othersBusy) LAG_RETRY_MS * refusals
                // Sunucu "Retry-After" verdiyse ona uy: sık deneme captcha ya da yasak getirebilir.
                else (retryAfterMs.takeIf { it > 0 } ?: min(15_000L, 2_000L * refusals)).coerceAtMost(MAX_RETRY_AFTER_MS)
                val until = System.currentTimeMillis() + wait
                seg.retryAt = until
                onEvent(EngineEvent.ConnectionRefused(seg.start, seg.lastError.orEmpty(), activeConnections.get(), wait))
                // Beklerken kalan işin hepsini çalışan bağlantılar bitirirse indirme bu bekleyişi beklemeden tamamlanır.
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
     * Diğer bağlantılar veri alırken, yanıt beklerken ya da az önce veri almışken gelen 401/403/423/429/503, sunucunun
     * eşzamanlı bağlantı sınırı demektir. Uzun süredir hiç veri gelmiyorsa aynı yanıt gerçek bir hatadır
     * (ör. süresi dolmuş bağlantı) ve indirme durur.
     */
    private fun isConnectionRefusal(e: DownloadError): Boolean {
        val othersBusy = activeConnections.get() > 0 || inFlight.get() > 0
        val recentData = lastDataAt > 0 && System.currentTimeMillis() - lastDataAt < REFUSAL_GRACE_MS
        if (!othersBusy && !recentData) return false
        return (e is DownloadError.Http && e.code in REFUSAL_CODES) ||
            (e is DownloadError.Network && e.httpCode in REFUSAL_CODES)
    }

    /** @return sunucu bağlantıyı reddettiyse true (parça bitmedi), parça bittiyse false. */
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
                // Sınırlı aralıkla istenen dilim bitti ya da küçültüldü; sıradaki dilim istenir.
                if (spec.boundedChunk > 0 && (seg.pos > before || chunkShrinks.get() != shrinks)) continue
                IOException("Sunucu bağlantıyı erken kapattı")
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
                throw (error as? DownloadError) ?: DownloadError.Network(error.message ?: "Ağ hatası", error)
            }
            // Range desteklenmiyorsa kaldığı yerden devam edilemez
            if (!spec.canSegment && spec.resumeSupport == ResumeSupport.NOT_SUPPORTED && seg.pos > 0) {
                if (!restartIfNotResumable) {
                    throw DownloadError.ResumeUnsupported("Sunucu devam ettirmeyi desteklemiyor; bağlantı koptu")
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
     * Parçanın kalanını tek HTTP isteğiyle indirir.
     * @return parça bittiyse true, akış erken bittiyse false.
     */
    private suspend fun streamRange(seg: Seg): Boolean {
        val from = seg.pos
        val to = seg.end
        val builder = Http.requestBuilder(httpUrl, spec.options)
        // Baştan başlayan ilk istek Range göndermez: bazı sunucular aralıklı istekleri (indirme yöneticilerini) kısar,
        // düz isteği tarayıcıya verdikleri hızla gönderir. Yanıt dosyanın sonuna kadar sürdüğünden normal sunucularda da
        // bağlantı yalnızca kendi payını okuyup bırakır.
        val bounded = spec.boundedChunk > 0 && spec.canSegment
        val plain = !bounded && spec.canSegment && from == 0L && seg.start == 0L && !rangePenalty
        seg.plain = plain
        if (plain) plainWorker = seg.worker
        val sendRange = (spec.canSegment || from > 0) && !plain
        // Açık uçlu aralık: parçası biten bağlantı, yeni istek açmadan arkasındaki işi aynı yanıttan okuyabilir.
        // Baştan istekte açık uçlu aralığı tüm dosya (200) gibi yanıtlayan sunucular olduğundan ilk parça kapalı istenir.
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
            throw DownloadError.Network(e.message ?: "Bağlantı hatası", e)
        } finally {
            inFlight.decrementAndGet()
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
        /** Yanıt dosyanın sonuna kadar sürüyor; parça bitince arkasındaki iş aynı yanıttan okunabilir. */
        var toEnd = false
        when {
            code == 206 -> {
                val range = Http.parseContentRange(resp.header("Content-Range"))
                if (range == null || range.first != from) {
                    throw DownloadError.ResumeUnsupported("Sunucu hatalı aralık döndürdü: ${resp.header("Content-Range")}")
                }
                if (spec.totalLength > 0 && range.third > 0 && range.third != spec.totalLength) {
                    throw DownloadError.FileChanged("Sunucudaki dosyanın boyutu değişti (${spec.totalLength} → ${range.third})")
                }
                toEnd = knownTotal > 0 && range.second == knownTotal - 1
            }
            code == 200 && spec.boundedChunk > 0 && resp.header("Content-Type")?.contains("html", true) == true -> {
                // Sunucu bu boydaki dilim yerine yine sayfa verdi: dilim küçültülüp yeniden istenir.
                val asked = Regex("bytes=(\\d+)-(\\d+)").find(resp.request.header("Range").orEmpty())
                    ?.let { it.groupValues[2].toLong() - it.groupValues[1].toLong() + 1 } ?: chunk
                val shrunk = synchronized(stateLock) {
                    // Başka bir bağlantı dilimi zaten küçülttüyse yalnızca yeni boyla yeniden istenir.
                    val smaller = when {
                        asked > chunk -> false
                        asked <= MIN_BOUNDED_CHUNK -> throw DownloadError.Network("Sunucu dosya yerine sayfa gönderdi")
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
                throw DownloadError.Http(code, "HTTP 416 Aralık karşılanamıyor")
            }
            code >= 400 && Http.isChallenge(resp) -> throw DownloadError.Challenge(code, "HTTP $code: Cloudflare robot doğrulaması")
            code == 408 || code == 425 || code == 429 || code in 500..599 -> {
                val wait = Http.retryAfterMs(resp.header("Retry-After"))
                wait?.let { retryAfterMs = it }
                throw DownloadError.Network(Http.describe(resp), httpCode = code, retryAfterMs = wait ?: 0)
            }
            code >= 400 -> throw DownloadError.Http(code, Http.describe(resp))
            else -> throw DownloadError.Unknown("Beklenmeyen yanıt: HTTP $code")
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
                // Düz akış daha hızlıysa aralıklı bağlantılar bırakılır; parçalarını düz akış devralır.
                if (rangePenalty && !seg.plain) return true
                val want = if (seg.end < 0) buf.size else min(buf.size.toLong(), seg.end - seg.pos + 1).toInt()
                if (want <= 0) {
                    if (seg.plain && !plainDecided) decidePlain(force = true)
                    // Parça bu arada başka bir yerden büyütülmüş olabilir.
                    if (toEnd && (absorbWaiting(seg) || synchronized(seg) { !seg.done })) continue
                    return true
                }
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
                var off = 0
                while (off < n) {
                    val written = writeChunk(seg, buf, off, n - off)
                    for (t in throttles) t.acquire(written)
                    off += written
                    // Parça bölündü ya da bitti; arkası devralınamıyorsa payımıza düşen kısım bitmiştir.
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
     * Sunucu bağlantı sınırı koyduysa parçasını bitiren bağlantı, hemen arkasındaki el değmemiş sahipsiz parçayı
     * yeni istek açmadan devralır: sınırlı bağlantılar işin kendi paylarını tek akışta indirir.
     */
    private fun absorbNext(seg: Seg): Boolean = synchronized(stateLock) {
        val plainMode = rangePenalty && seg.plain
        if (!refusedAny && !plainMode) return false
        // Düz akış arkasındaki parçayı, aralıklı bağlantının indirdiği kısmıyla birlikte devralır: akışta atlamak
        // mümkün olmadığından o baytlar yeniden okunup aynı yere yazılır.
        val next = segments.firstOrNull {
            !it.active && it.start == seg.end + 1 && (plainMode || (!it.done && it.pos == it.start))
        } ?: return false
        if (next.pos > next.start) downloaded.addAndGet(-(next.pos - next.start))
        synchronized(seg) { seg.end = next.end }
        segments.remove(next)
        true
    }

    /**
     * Sunucunun bağlantı sınırı dolduysa sahipsiz parçalar sırasını beklemez: hemen önlerinde dosyanın sonuna kadar
     * okuyan bağlantının payına katılır. Böylece her bağlantının tek istekte okuyacağı aralık baştan belli olur.
     */
    private fun absorbIdle() {
        synchronized(stateLock) {
            if (!limitFull()) return
            for (seg in segments.filter { it.active && it.streaming && !it.done }) {
                while (absorbNext(seg)) { }
            }
        }
    }

    /** Düz akışta arkadaki parçanın bağlantısı kapanırken kısa süre beklenir; yoksa yeni istek açmak gerekirdi. */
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
     * Normal sunucuda düz akış da aralıklı bağlantılar da aşağı yukarı aynı hızda gider. Düz akış bağlantı başına
     * aralıklılardan belirgin biçimde hızlıysa sunucu aralıklı istekleri kısıyordur: diğer bağlantılar bırakılır ve
     * dosyanın kalanı düz akıştan okunur. Böyle sunucular toplam hızı da bağlantılar arasında paylaştırdığından düz akış
     * yalnız kalınca daha da hızlanır.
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
        // Her aralıklı bağlantının kendi hızının ortalaması; ölçülebilecek kadar veri yoksa karar verilmez.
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
            throw DownloadError.Storage(e.message ?: "Diske yazılamadı", e)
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
