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

/** İndirmenin arayüze ve denetleyiciye gösterdiği ortak durum. */
interface Downloader {
    val downloadedBytes: Long
    /** Bilinen ya da tahmin edilen toplam; bilinmiyorsa -1. */
    val totalBytes: Long
    val connectionCount: Int
    val serverConnectionLimit: Int
    /** Sunucu aralıklı istekleri kıstığı için dosyanın kalanı tek düz akıştan iniyor. */
    val rangeThrottled: Boolean get() = false
    fun segmentInfos(): List<SegmentInfo>
}

/**
 * Sunucunun istek sınırı (HTTP 429/503) için ortak kapı. Sınır sayılan istek sayısı olduğundan asıl ayar istekler
 * arasındaki en kısa süredir: sınıra takılınca bu süre, takıldığı andaki hızın yarısına (uzun yasak koyan sunucularda
 * sekizde birine) iner, bağlantı sayısı da yarıya iner; süren bir yasak bitene kadar hiç istek gönderilmez.
 * Sorunsuz geçen her [RECOVER_EVERY] istekte bağlantı bir artar ve kısa yasak koyan sunucularda aralık %10 kısalır.
 * Aynı sunucudan inen izler ve indirmeler aynı kapıyı paylaşır; öğrenilen sınır [onLearned] ile saklanıp sonraki
 * indirmelere [initial] olarak verilir.
 */
class RateGate(
    private val maxConcurrent: Int,
    private val baseBackoffMs: Long = 10_000,
    initial: Limits? = null,
    private val minIntervalMs: Long = 20,
    private val onLearned: (Limits) -> Unit = {},
) {
    /**
     * [bannedUntil]: sunucunun koyduğu yasağın bittiği an (epoch ms); uygulama yeniden açılsa da beklenir.
     * [at]: sınırın öğrenildiği an.
     */
    data class Limits(
        val concurrent: Int, val intervalMs: Long, val longBan: Boolean = false, val bannedUntil: Long = 0, val at: Long = 0,
    ) {
        fun encode() = "$concurrent:$intervalMs:${if (longBan) 1 else 0}:$bannedUntil:$at"

        /** Sunucular kısıtlamayı zamanla kaldırır: öğrenilen istek aralığı, sınırdan sonra geçen her saatte yarıya iner. */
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
    /** Sınırı bilinmeyen sunucuya iki bağlantıyla başlanır, parçalar geldikçe artar (ani istek yağmuru yasak getirir). */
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
    /** Son yasaktan (ya da başlangıçtan) beri gönderilen istekler. */
    private var sinceBan = 0
    private val starts = ArrayDeque<Long>()

    val limit: Int get() = synchronized(lock) { allowed }
    val limited: Boolean get() = synchronized(lock) { intervalMs > 0 || allowed < maxConcurrent }
    val interval: Long get() = synchronized(lock) { intervalMs }

    /** Bekleyenlerin öncelikleri (parça sırası) ve sayıları; sıra küçük olan önce geçer. */
    private val waiting = java.util.TreeMap<Long, Int>()

    /**
     * Bağlantı hakkı alır. Hak, bekleyenler arasında [priority] değeri en küçük olana verilir: parçalar dosyaya sırayla
     * yazıldığından öndeki parçanın geride kalması tüm indirmeyi bekletir.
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

    /** Duyurulmuş bir yasak bittiyse bir kez true döner. */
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
                // Uzun yasak koyan sunucuda saniyede bir isteğin altına inilmez.
                longBan -> maxOf(floor, intervalMs * 8 / 10)
                else -> (intervalMs * 9 / 10).let { if (it < minIntervalMs) 0 else it }
            }
            Limits(allowed, intervalMs, longBan, pauseUntil, System.currentTimeMillis())
        }
        onLearned(learned)
    }

    /** Yeni bir sınır olayıysa beklenecek süreyi döndürür; süren bir beklemenin parçasıysa null. */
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
            // İlk istek dalgası reddedildiyse bu, önceden süren (uygulama kapalıyken ya da tarayıcıda başlamış) bir
            // yasaktır; hızımız suçlu değildir, ayar değişmez.
            val leftover = sinceBan <= allowed
            sinceBan = 0
            if (leftover) {
                starts.clear()
                return@synchronized backoff to Limits(allowed, intervalMs, longBan, pauseUntil, now)
            }
            everLimited = true
            strikes++
            val observed = if (starts.size >= 2) (starts.last() - starts.first()) / (starts.size - 1) else 0
            // Uzun yasak koyan sunucuda deneme pahalıdır: en fazla saniyede bir istek.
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

/** Birden fazla izi aynı anda indiren indiricilerin toplam durumu. */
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
        val first = parts.first().segmentInfos().firstOrNull()
        return listOf(
            SegmentInfo(state, active = true, connected = first?.connected ?: false, lastError = first?.lastError, retryAt = first?.retryAt ?: 0, worker = 0)
        )
    }
}

/** Akış parçasının durumu: [DONE] kendi dosyasında birleştirilmeyi bekliyor, [MERGED] ana dosyaya eklendi. */
enum class StreamSegmentStatus { PENDING, DOWNLOADING, DONE, MERGED, FAILED, SKIPPED }

/** Akış Yönetimi ekranındaki bir parça; [start] ve [duration] saniye, [error] sunucunun hata kodu. */
data class StreamSegmentInfo(
    val index: Int,
    val start: Double,
    val duration: Double,
    val status: StreamSegmentStatus,
    val bytes: Long,
    val error: String?,
)

/**
 * HLS indirmesinin kalıcı durumu: baştan kaç parça ve kaç bayt ana dosyaya eklendi, eklenirken hangi parçalar atlandı ve
 * hangi parçalar inemedi (parça numarası → hata kodu). İnmiş ama henüz eklenmemiş parçalar kendi dosyalarında durur.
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

        /** İz başına ilerleme, ";" ile ayrılır; tek izli eski kayıtlar da okunur. */
        fun decodeAll(text: String?): List<HlsProgress>? =
            text?.split(';')?.map { decode(it) ?: return null }?.takeIf { it.isNotEmpty() }

        fun encodeAll(list: List<HlsProgress>) = list.joinToString(";") { it.encode() }
    }
}

/**
 * HLS medya listesini indirir. [download] parçaları [connections] bağlantıyla paralel olarak her birini kendi dosyasına
 * ([segmentDir]) indirir; sunucunun kalıcı hata verdiği parça indirmeyi durdurmaz, hatalı diye işaretlenir. [merge]
 * parçaları sırayla ana dosyaya ekleyip siler; inemeyen parçalar atlanır. Kaldığı yerden devamda inmiş parçalar dosyalarından
 * tanınır; hatalı parçalardan yalnızca [retry] içindekiler (null ise hepsi) yeniden denenir.
 * AES-128 şifreli parçalar çözülür; resim kılığına sokulmuş (başına PNG/JPEG başlığı eklenmiş) TS parçaları ayıklanır.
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
    /** Adresin sunucusunun istek kapısı; sınırlar sunucu başına öğrenilir. */
    private val gateFor: (String) -> RateGate = { gate },
    /** İstek sınırı yüzünden bu kadar süre hiç parça inmezse vazgeçilir. */
    private val rateLimitGiveUpMs: Long = 15 * 60_000L,
    private val onEvent: (EngineEvent) -> Unit = {},
) : Downloader {

    private val segments = media.segments
    private val startIndex = resume?.segments?.coerceIn(0, segments.size) ?: 0
    private val written = AtomicLong(if (startIndex > 0) resume!!.bytes else 0)
    /** Baştan ana dosyaya eklenmiş ya da atlanmış parça sayısı. */
    @Volatile private var prefix = startIndex
    private val skipped = Collections.synchronizedList(ArrayList(resume?.skipped.orEmpty().filter { it < startIndex }))
    private val failed = ConcurrentHashMap(resume?.failed.orEmpty().filterKeys { it in startIndex until segments.size })
    private val status = AtomicReferenceArray<StreamSegmentStatus>(segments.size)
    private val sizes = AtomicLongArray(segments.size)
    private val starts = DoubleArray(segments.size).also { s -> for (i in 1 until s.size) s[i] = s[i - 1] + segments[i - 1].duration }
    /** Kendi dosyasında bekleyen parçaların baytları. */
    private val stored = AtomicLong(0)
    /** Sürmekte olan isteklerde alınmış baytlar. */
    private val pending = AtomicLong(0)
    private val active = AtomicInteger(0)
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

    /** Diske yazılmış baytlar: ana dosyadakiler ve kendi dosyalarında bekleyen parçalar. */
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

    /** İnemeyen parça sayısı. */
    val failedCount: Int get() = failed.size

    override fun segmentInfos(): List<SegmentInfo> {
        val total = totalBytes
        val state = SegmentState(0, if (total > 0) total - 1 else -1, downloadedBytes)
        val waitUntil = gate.waitingUntil()
        val waiting = waitUntil > System.currentTimeMillis()
        return listOf(
            SegmentInfo(
                state, active = !finished, connected = !waiting && active.get() > 0,
                lastError = if (waiting) "Sunucunun istek sınırı" else null, retryAt = if (waiting) waitUntil else 0, worker = 0,
            )
        )
    }

    fun streamSegments(): List<StreamSegmentInfo> = List(segments.size) { i ->
        StreamSegmentInfo(i, starts[i], segments[i].duration, status.get(i), sizes.get(i), failed[i])
    }

    /** İndirip birleştirir; inemeyen parça kalırsa birleştirmeden hata verir. */
    suspend fun run(): HlsProgress {
        val missing = download()
        if (missing > 0) throw DownloadError.Unknown("$missing parça inemedi")
        return merge()
    }

    /** Eksik parçaları kendi dosyalarına indirir; inemeyen parça sayısını döndürür. */
    suspend fun download(): Int = withContext(Dispatchers.IO) {
        if (!media.endList) throw DownloadError.Unknown("Canlı yayınlar henüz indirilemiyor")
        if (segments.isEmpty()) throw DownloadError.Unknown("Listede parça yok")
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
        // Hiçbir parça inmediyse sorun tek tek parçalarda değil, bağlantının kendisindedir.
        val anyDone = segments.indices.any { status.get(it) == StreamSegmentStatus.DONE || status.get(it) == StreamSegmentStatus.MERGED }
        if (!anyDone && queue.size > 3 && failedNow.get() == queue.size) firstError.get()?.let { throw it }
        failed.size
    }

    /** İnmiş parçaları sırayla ana dosyaya ekler; inemeyenleri atlar. */
    suspend fun merge(): HlsProgress = withContext(Dispatchers.IO) {
        sink.truncate(written.get())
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
            if (!tmp.renameTo(f)) throw IOException("Parça dosyası kaydedilemedi: ${f.name}")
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
                }
            }
        } catch (e: IOException) {
            throw DownloadError.Storage(e.message ?: e.javaClass.simpleName, e)
        }
    }

    /** Parçayı kendi dosyasına indirir; sunucu kalıcı hata verirse parçayı hatalı işaretleyip hatayı döndürür. */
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

    /** Yavaşlamanın sebebini anlatmak için akışın o anki durumu. */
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

    /** Adresin bağlı olduğu yansı öneki; yansı yoksa null. */
    private fun mirrorOf(url: String): String? = media.mirrors.filter { url.startsWith(it) }.maxByOrNull { it.length }

    /** Yasaklı yansıdaki parça, yasağı olmayan bir yansıdan istenir; hepsi yasaklıysa yasağı en önce biten seçilir. */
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
                    return out.toByteArray()
                }
            } catch (e: DownloadError.Network) {
                pending.addAndGet(-received)
                if (e.httpCode == 429 || e.httpCode == 503) {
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
                    attempt++
                    if (attempt > maxRetries) throw e
                    onEvent(EngineEvent.SegmentRetry(index, e.message ?: "", attempt, maxRetries))
                    retryIn = maxOf(minOf(30_000L, 1_000L shl minOf(attempt - 1, 5)), e.retryAfterMs)
                }
            } finally {
                active.decrementAndGet()
                if (gated) gate.release()
            }
            // Bekleme sırasında bağlantı hakkı bırakılır; istek sınırı beklemesi gate.acquire() içinde sürer.
            delay(retryIn)
        }
    }

    private suspend fun keyBytes(key: HlsKey): ByteArray {
        val uri = key.uri ?: throw DownloadError.Unknown("Şifre anahtarının adresi yok")
        keys[uri]?.let { return it }
        return keyLock.withLock {
            keys[uri] ?: fetch(uri, null, -1).also { data ->
                if (data.size != 16) throw DownloadError.Unknown("Şifre anahtarı geçersiz (${data.size} bayt)")
                keys[uri] = data
            }
        }
    }

    private suspend fun decrypt(data: ByteArray, key: HlsKey, sequence: Long): ByteArray {
        if (key.method != "AES-128") throw DownloadError.Unknown("${key.method} şifreli (DRM) akışlar indirilemez")
        val secret = SecretKeySpec(keyBytes(key), "AES")
        val iv = key.iv ?: ByteBuffer.allocate(16).putLong(8, sequence).array()
        val direct = if (data.size % 16 == 0) decryptFrom(data, 0, secret, iv) else null
        if (direct != null && (!media.isTs || direct.firstOrNull() == SYNC)) return direct
        // Şifreli verinin başına sahte resim başlığı eklenmiş olabilir: şifreli kısmın başladığı yer aranır.
        if (media.isTs) {
            findCipherStart(data, secret, iv)?.let { start -> decryptFrom(data, start, secret, iv)?.let { return it } }
        }
        return direct ?: throw DownloadError.Unknown("Parça çözülemedi (${data.size} bayt)")
    }

    private fun decryptFrom(data: ByteArray, start: Int, secret: SecretKeySpec, iv: ByteArray): ByteArray? {
        val len = data.size - start
        if (len <= 0 || len % 16 != 0) return null
        return runCatching {
            Cipher.getInstance("AES/CBC/PKCS5Padding").apply { init(Cipher.DECRYPT_MODE, secret, IvParameterSpec(iv)) }.doFinal(data, start, len)
        }.recoverCatching {
            // Bazı sunucular dolgusuz şifreler.
            Cipher.getInstance("AES/CBC/NoPadding").apply { init(Cipher.DECRYPT_MODE, secret, IvParameterSpec(iv)) }.doFinal(data, start, len)
        }.getOrNull()
    }

    /**
     * CBC'de her blok, bir önceki şifreli blokla çözülebilir; bu yüzden aday başlangıçlarda yalnızca birkaç blok çözülüp
     * TS eşzaman baytları (0., 188. ve 376. konumda 0x47) aranır.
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
        private const val INIT = "init.seg"
        private const val TS_PACKET = 188
        private const val SYNC = 0x47.toByte()

        /**
         * MPEG-TS paketleri 0x47 ile başlar ve 188 baytta bir tekrarlar. Başına sahte resim başlığı eklenmiş parçalarda
         * gerçek akışın başladığı ilk konum aranır; bulunamazsa veri olduğu gibi bırakılır.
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
