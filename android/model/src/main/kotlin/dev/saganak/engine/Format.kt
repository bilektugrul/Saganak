package dev.saganak.engine

import java.util.Locale

object Format {
    /** A recorded length as a clock: 4:05, 1:02:03. */
    fun clock(ms: Long): String {
        val s = ms / 1000
        return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60) else "%d:%02d".format(s / 60, s % 60)
    }

    private val UNITS = arrayOf("B", "KB", "MB", "GB", "TB")
    private val BIT_UNITS = arrayOf("bit", "Kbit", "Mbit", "Gbit", "Tbit")

    fun bytes(value: Long, locale: Locale = Locale.getDefault()): String {
        if (value < 0) return "?"
        if (value < 1024) return "$value B"
        var v = value.toDouble()
        var i = 0
        while (v >= 1024 && i < UNITS.size - 1) { v /= 1024; i++ }
        return String.format(locale, if (v >= 100) "%.0f %s" else if (v >= 10) "%.1f %s" else "%.2f %s", v, UNITS[i])
    }

    fun speed(bytesPerSec: Long, bits: Boolean = false, locale: Locale = Locale.getDefault()): String {
        if (!bits) return bytes(bytesPerSec, locale) + "/s"
        var v = bytesPerSec * 8.0
        var i = 0
        while (v >= 1000 && i < BIT_UNITS.size - 1) { v /= 1000; i++ }
        return String.format(locale, if (v >= 100) "%.0f %s/s" else "%.1f %s/s", v, BIT_UNITS[i])
    }

    /** 3725 → "1 sa 2 dk", 75 → "1 dk 15 sn". */
    fun duration(seconds: Long, h: String = "sa", m: String = "dk", s: String = "sn"): String {
        if (seconds < 0) return "∞"
        val hh = seconds / 3600
        val mm = (seconds % 3600) / 60
        val ss = seconds % 60
        return when {
            hh > 99 -> "${hh / 24} g"
            hh > 0 -> "$hh $h $mm $m"
            mm > 0 -> "$mm $m $ss $s"
            else -> "$ss $s"
        }
    }
}
