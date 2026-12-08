package dev.saganak.engine

/**
 * Toplu indirme desenleri:
 *  - `https://x.com/img[001-120].jpg` → img001 … img120 (sıfır dolgulu)
 *  - `https://x.com/part[1-9].zip`
 *  - `https://x.com/[a-f].bin`
 * Birden fazla desen kartezyen çarpımla genişletilir.
 */
object UrlPatterns {
    private val PATTERN = Regex("""\[(\d+)-(\d+)(?::(\d+))?]|\[([a-zA-Z])-([a-zA-Z])]""")
    const val MAX_EXPANSION = 5_000

    fun hasPattern(text: String): Boolean = PATTERN.containsMatchIn(text)

    fun expand(text: String): List<String> {
        val match = PATTERN.find(text) ?: return listOf(text)
        val prefix = text.substring(0, match.range.first)
        val suffix = text.substring(match.range.last + 1)
        val values: List<String> = if (match.groupValues[1].isNotEmpty()) {
            val a = match.groupValues[1]
            val b = match.groupValues[2]
            val step = match.groupValues[3].toIntOrNull()?.coerceAtLeast(1) ?: 1
            val from = a.toLong()
            val to = b.toLong()
            val width = if (a.length > 1 && a.startsWith("0")) a.length else 0
            val range = if (from <= to) (from..to step step.toLong()) else (from downTo to step step.toLong())
            range.take(MAX_EXPANSION).map { if (width > 0) it.toString().padStart(width, '0') else it.toString() }
        } else {
            val a = match.groupValues[4][0]
            val b = match.groupValues[5][0]
            (if (a <= b) (a..b) else (a downTo b)).map { it.toString() }
        }
        val rest = expand(suffix)
        val out = ArrayList<String>()
        for (v in values) for (r in rest) {
            out += prefix + v + r
            if (out.size >= MAX_EXPANSION) return out
        }
        return out
    }

    private val URL_REGEX = Regex("""(?i)\b(?:https?|ftp)://[^\s<>"'`]+""")

    /** Serbest metinden (pano, paylaşılan metin) tüm URL'leri çıkarır. */
    fun extractUrls(text: String): List<String> =
        URL_REGEX.findAll(text).map { it.value.trimEnd('.', ',', ')', ';', '!', '?') }.distinct().toList()

    fun isHttpUrl(text: String): Boolean =
        text.trim().let { (it.startsWith("http://", true) || it.startsWith("https://", true)) && it.length > 10 && !it.contains(' ') }
}
