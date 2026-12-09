package dev.saganak.engine

import kotlinx.coroutines.delay
import java.util.concurrent.atomic.AtomicLong

/**
 * Token bucket hız sınırlayıcı. [bytesPerSecond] <= 0 ise sınırsızdır ve çalışma anında değiştirilebilir.
 * Birden fazla indirme aynı örneği paylaşarak global sınır uygular.
 */
class Throttle(bytesPerSecond: Long = 0) {

    @Volatile
    var bytesPerSecond: Long = bytesPerSecond
        set(value) {
            field = value
            synchronized(lock) {
                available = 0.0
                lastRefill = System.nanoTime()
            }
        }

    private val lock = Any()
    private var available = 0.0
    private var lastRefill = System.nanoTime()

    val unlimited: Boolean get() = bytesPerSecond <= 0

    suspend fun acquire(bytes: Int) {
        if (bytes <= 0) return
        while (true) {
            val rate = bytesPerSecond
            if (rate <= 0) return
            val waitNanos: Long = synchronized(lock) {
                val now = System.nanoTime()
                val elapsed = (now - lastRefill).coerceAtLeast(0)
                lastRefill = now
                // En fazla 1 saniyelik patlamaya izin ver
                available = (available + elapsed * rate / 1e9).coerceAtMost(rate.toDouble())
                if (available >= bytes || (available >= rate && bytes > rate)) {
                    available -= bytes
                    0L
                } else {
                    ((bytes - available) * 1e9 / rate).toLong().coerceAtLeast(1_000_000)
                }
            }
            if (waitNanos == 0L) return
            delay((waitNanos / 1_000_000).coerceIn(1, 1000))
        }
    }

    companion object {
        val UNLIMITED = Throttle(0)
    }
}

/** Kayan pencere hız ölçer (bayt/sn) ve ETA hesaplayıcı. */
class SpeedMeter(private val windowMs: Long = 3_000) {
    private val samples = ArrayDeque<Pair<Long, Long>>()
    private val lastTotal = AtomicLong(0)

    @Synchronized
    fun sample(totalBytes: Long, nowMs: Long = System.currentTimeMillis()): Long {
        lastTotal.set(totalBytes)
        samples.addLast(nowMs to totalBytes)
        while (samples.size > 2 && nowMs - samples.first().first > windowMs) samples.removeFirst()
        if (samples.size < 2) return 0
        val (t0, b0) = samples.first()
        val dt = nowMs - t0
        if (dt <= 0) return 0
        return ((totalBytes - b0) * 1000 / dt).coerceAtLeast(0)
    }

    @Synchronized
    fun reset() = samples.clear()

    companion object {
        /** Saniye cinsinden kalan süre; bilinmiyorsa -1. */
        fun eta(remaining: Long, speed: Long): Long =
            if (speed <= 0 || remaining < 0) -1 else (remaining + speed - 1) / speed
    }
}

/**
 * Sunucunun hızı zamanla kısıp kısmadığını izler. Son [windowMs] içindeki ortalama hız, görülen en yüksek ortalamanın
 * [dropRatio] katının altında [sustainMs] boyunca kalırsa bir kez uyarır; hız bundan sonra yeniden yarıya inerse tekrar
 * uyarır. Hız sınırı, yasak ya da ağ beklemesi gibi bizim kaynaklı yavaşlamalarda [sample]'a `excluded = true` verilir.
 */
class SlowdownDetector(
    private val windowMs: Long = 20_000,
    private val sustainMs: Long = 30_000,
    private val dropRatio: Double = 0.4,
    private val minPeak: Long = 256 * 1024,
) {
    data class Slowdown(val peak: Long, val current: Long)

    private val samples = ArrayDeque<Pair<Long, Long>>()
    private var peak = 0L
    private var lowSince = 0L
    private var warnedAt = 0L

    @Synchronized
    fun sample(speed: Long, nowMs: Long = System.currentTimeMillis(), excluded: Boolean = false): Slowdown? {
        if (excluded) {
            samples.clear()
            lowSince = 0
            return null
        }
        samples.addLast(nowMs to speed)
        while (samples.isNotEmpty() && nowMs - samples.first().first > windowMs) samples.removeFirst()
        if (nowMs - samples.first().first < windowMs * 3 / 4) return null
        val average = samples.sumOf { it.second } / samples.size
        if (average > peak) peak = average
        val threshold = if (warnedAt > 0) warnedAt / 2 else (peak * dropRatio).toLong()
        if (peak < minPeak || average >= threshold) {
            lowSince = 0
            return null
        }
        if (lowSince == 0L) lowSince = nowMs
        if (nowMs - lowSince < sustainMs) return null
        lowSince = 0
        warnedAt = average
        return Slowdown(peak, average)
    }

    @Synchronized
    fun reset() {
        samples.clear()
        lowSince = 0
    }
}
