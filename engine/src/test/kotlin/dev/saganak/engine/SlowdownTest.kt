package dev.saganak.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class SlowdownTest {

    private val mb = 1024L * 1024

    /** Feeds a speed sample every 500 ms; returns the first warning. */
    private fun feed(d: SlowdownDetector, from: Long, seconds: Int, speed: Long, excluded: Boolean = false): Pair<Long, SlowdownDetector.Slowdown?> {
        var t = from
        var warning: SlowdownDetector.Slowdown? = null
        repeat(seconds * 2) {
            t += 500
            d.sample(speed, t, excluded)?.let { if (warning == null) warning = it }
        }
        return t to warning
    }

    @Test fun warnsOnceWhenServerThrottlesAndAgainOnFurtherDrop() {
        val d = SlowdownDetector()
        var (t, w) = feed(d, 0, 60, 5 * mb)
        assertNull(w)
        feed(d, t, 60, 600 * 1024).let { t = it.first; w = it.second }
        assertNotNull("a drop from 5 MB/s to 600 KB/s should be warned", w)
        assertEquals(5 * mb, w!!.peak)
        feed(d, t, 60, 500 * 1024).let { t = it.first; w = it.second }
        assertNull("no repeat warning on small fluctuation", w)
        feed(d, t, 60, 200 * 1024).let { w = it.second }
        assertNotNull("warns again when it halves again", w)
    }

    @Test fun ignoresOwnLimitsAndShortDips() {
        val d = SlowdownDetector()
        var (t, w) = feed(d, 0, 60, 5 * mb)
        feed(d, t, 120, 300 * 1024, excluded = true).let { t = it.first; w = it.second }
        assertNull("a speed limit or ban wait isn't throttling", w)
        feed(d, t, 15, 300 * 1024).let { t = it.first; w = it.second }
        assertNull("a short drop doesn't count", w)
        feed(d, t, 60, 5 * mb).let { w = it.second }
        assertNull(w)
        val slow = SlowdownDetector()
        assertNull("an already slow connection makes no warning", feed(slow, 0, 120, 100 * 1024).second)
    }
}
