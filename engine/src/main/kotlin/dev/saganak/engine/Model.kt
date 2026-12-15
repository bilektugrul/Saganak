package dev.saganak.engine

/** Sunucunun kaldığı yerden devam etmeyi (HTTP Range) destekleyip desteklemediği. */
enum class ResumeSupport {
    SUPPORTED,
    NOT_SUPPORTED,
    UNKNOWN;

    val isResumable: Boolean get() = this == SUPPORTED
}

/** Bir URL'nin analiz sonucu. */
data class ProbeResult(
    val requestUrl: String,
    val finalUrl: String,
    val httpCode: Int,
    /** Bayt cinsinden toplam boyut; bilinmiyorsa -1. */
    val contentLength: Long,
    val resumeSupport: ResumeSupport,
    val fileName: String,
    val mimeType: String?,
    val etag: String?,
    val lastModified: String?,
    val contentEncoding: String?,
    /** Sunucu istenen kimliği kabul etmeyip başkasını kabul ettiyse o kimlik; indirme de onunla yapılmalı. */
    val userAgent: String? = null,
    /**
     * Sunucu dosyanın tamamını ya da sonuna kadarını isteyene dosya yerine bir sayfa veriyor, sınırlı aralıkları ise
     * veriyor (ör. Google Drive'ın "kota aşıldı" sayfası); dosya sınırlı aralıklarla indirilmeli.
     */
    val boundedRanges: Boolean = false,
) {
    val sizeKnown: Boolean get() = contentLength >= 0

    /** Çok bağlantılı indirme yalnızca boyut bilinip Range destekleniyorsa mümkündür. */
    val supportsSegmentation: Boolean
        get() = resumeSupport == ResumeSupport.SUPPORTED && sizeKnown && contentEncoding.isNullOrEmpty()
}

/** İstek seçenekleri: başlıklar, kimlik, kullanıcı ajanı. */
data class RequestOptions(
    val userAgent: String? = null,
    val referer: String? = null,
    val cookies: String? = null,
    /** "kullanıcı:parola" biçiminde Basic auth. */
    val basicAuth: String? = null,
    val headers: Map<String, String> = emptyMap(),
)

/**
 * Bir segmentin kalıcı durumu. [end] dahildir; boyut bilinmiyorsa -1.
 * [position] bir sonraki yazılacak mutlak bayt konumudur.
 */
data class SegmentState(
    val start: Long,
    val end: Long,
    val position: Long,
) {
    val done: Boolean get() = end >= 0 && position > end
    val downloaded: Long get() = position - start
    val remaining: Long get() = if (end < 0) Long.MAX_VALUE else (end - position + 1).coerceAtLeast(0)

    fun encode(): String = "$start:$end:$position"

    companion object {
        fun decode(text: String): SegmentState? {
            val p = text.split(':')
            if (p.size != 3) return null
            return SegmentState(p[0].toLongOrNull() ?: return null, p[1].toLongOrNull() ?: return null, p[2].toLongOrNull() ?: return null)
        }

        fun encodeAll(list: List<SegmentState>): String = list.joinToString(";") { it.encode() }
        fun decodeAll(text: String?): List<SegmentState> =
            text.orEmpty().split(';').filter { it.isNotBlank() }.mapNotNull { decode(it) }
    }
}

/** Bir bağlantının anlık durumu: parçası, iş alıp almadığı ve sunucudan veri okuyup okumadığı. */
data class SegmentInfo(
    val state: SegmentState,
    val active: Boolean,
    val connected: Boolean,
    /** Son bağlantı denemesinin hatası (ör. sunucu bağlantı sınırı nedeniyle HTTP 429); veri gelince temizlenir. */
    val lastError: String? = null,
    /** Reddedilen bağlantının yeniden deneneceği an (epoch ms); yoksa 0. */
    val retryAt: Long = 0,
    /** Parçayı o an indiren bağlantının sırası (0'dan); sahipsizse -1. */
    val worker: Int = -1,
)

/** İndirme görevinin tanımı. */
data class DownloadSpec(
    val url: String,
    val options: RequestOptions = RequestOptions(),
    /** Bilinen toplam boyut, bilinmiyorsa -1. */
    val totalLength: Long,
    val resumeSupport: ResumeSupport,
    val etag: String? = null,
    val lastModified: String? = null,
    /** En fazla eşzamanlı bağlantı. */
    val connections: Int = 8,
    /** Bir segmentin bölünebilmesi için en küçük kalan boyut. */
    val minSplitSize: Long = 512 * 1024L,
    /** Segment başına art arda yeniden deneme sayısı (ağ hatalarında). */
    val maxRetries: Int = 8,
    val bufferSize: Int = 64 * 1024,
    /** Bu kadar ms boyunca hiç veri gelmezse bağlantı yeniden kurulur. */
    val stallTimeoutMs: Long = 30_000,
    /** 0'dan büyükse her istek en fazla bu kadar bayt ister; açık uçlu ve aralıksız istek gönderilmez. */
    val boundedChunk: Long = 0,
) {
    val canSegment: Boolean get() = resumeSupport == ResumeSupport.SUPPORTED && totalLength > 0
}

/** Görev hata türleri. Arayüz bu türe göre kullanıcıya doğru eylemi önerir. */
sealed class DownloadError(message: String, cause: Throwable? = null) : Exception(message, cause) {
    /** Geçici ağ hatası; yeniden denenebilir. */
    class Network(
        message: String,
        cause: Throwable? = null,
        val httpCode: Int = 0,
        /** Sunucunun "Retry-After" ile istediği bekleme (ms); yoksa 0. */
        val retryAfterMs: Long = 0,
    ) : DownloadError(message, cause)

    /** Sunucu kalıcı hata döndürdü (403/404/410 ...). Genelde bağlantının süresi dolmuştur. */
    class Http(val code: Int, message: String) : DownloadError(message) {
        val linkExpired: Boolean get() = code == 401 || code == 403 || code == 404 || code == 410
    }

    /** Cloudflare gibi bir koruma, insan doğrulaması (robot kontrolü) istiyor. */
    class Challenge(val code: Int, message: String) : DownloadError(message)

    /** Sunucudaki dosya indirme sırasında değişti (ETag/Last-Modified uyuşmuyor). */
    class FileChanged(message: String) : DownloadError(message)

    /** Sunucu artık Range desteklemiyor; kaldığı yerden devam edilemez. */
    class ResumeUnsupported(message: String) : DownloadError(message)

    /** Diske yazma hatası (alan yok, izin yok ...). */
    class Storage(message: String, cause: Throwable? = null) : DownloadError(message, cause)

    /** Diğer beklenmeyen hatalar. */
    class Unknown(message: String, cause: Throwable? = null) : DownloadError(message, cause)

    val retryable: Boolean get() = this is Network
}
