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
