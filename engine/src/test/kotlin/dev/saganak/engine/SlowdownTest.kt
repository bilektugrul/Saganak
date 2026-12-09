package dev.saganak.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class SlowdownTest {

    private val mb = 1024L * 1024

    /** Her 500 ms'de bir hız örneği verir; ilk uyarıyı döndürür. */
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
        assertNotNull("5 MB/s'ten 600 KB/s'e düşüş uyarılmalı", w)
        assertEquals(5 * mb, w!!.peak)
        feed(d, t, 60, 500 * 1024).let { t = it.first; w = it.second }
        assertNull("küçük dalgalanmada tekrar uyarılmamalı", w)
        feed(d, t, 60, 200 * 1024).let { w = it.second }
        assertNotNull("yeniden yarıya inince tekrar uyarılmalı", w)
    }

    @Test fun ignoresOwnLimitsAndShortDips() {
        val d = SlowdownDetector()
        var (t, w) = feed(d, 0, 60, 5 * mb)
        feed(d, t, 120, 300 * 1024, excluded = true).let { t = it.first; w = it.second }
        assertNull("hız sınırı ya da yasak beklemesi kısıntı sayılmaz", w)
        feed(d, t, 15, 300 * 1024).let { t = it.first; w = it.second }
        assertNull("kısa düşüş sayılmaz", w)
        feed(d, t, 60, 5 * mb).let { w = it.second }
        assertNull(w)
        val slow = SlowdownDetector()
        assertNull("zaten yavaş bağlantı uyarı üretmez", feed(slow, 0, 120, 100 * 1024).second)
    }
}
