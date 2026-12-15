package dev.saganak.engine

import kotlinx.coroutines.delay
import java.util.concurrent.atomic.AtomicLong

/**
 * Token bucket rate limiter. Unlimited when [bytesPerSecond] <= 0, and can be changed at runtime.
 * Several downloads sharing the same instance apply a global limit.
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

/** Sliding-window speed meter (bytes/s) and ETA calculator. */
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
        /** Remaining time in seconds; -1 if unknown. */
        fun eta(remaining: Long, speed: Long): Long =
            if (speed <= 0 || remaining < 0) -1 else (remaining + speed - 1) / speed
    }
}

/**
 * Watches whether the server throttles the speed over time. If the average speed over the last [windowMs] stays below
 * [dropRatio] times the highest average seen for [sustainMs], it warns once; if the speed halves again after that, it
 * warns again. For slowdowns caused by us, such as a speed limit, a ban or waiting for the network, pass `excluded = true` to [sample].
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
