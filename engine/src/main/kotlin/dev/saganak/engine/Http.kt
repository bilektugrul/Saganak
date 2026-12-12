package dev.saganak.engine

import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.ConnectionPool
import okhttp3.Credentials
import okhttp3.Dispatcher
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import okhttp3.Response
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException

object Http {

    const val ANDROID_USER_AGENT =
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Mobile Safari/537.36"
    const val WINDOWS_USER_AGENT =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36"

    /** Tarayıcı kimliğiyle gelen ama tarayıcı gibi el sıkışmayan bağlantıyı kesen sunucular için. */
    const val NEUTRAL_USER_AGENT = "Saganak"

    /** Ayarlarda varsayılan seçilmemişse kullanılan; masaüstünde Windows kimliğine çevrilir. */
    @Volatile var platformUserAgent = ANDROID_USER_AGENT

    /** İstekte kimlik verilmediğinde gönderilen; ayarlardaki varsayılanı izler. */
    @Volatile var defaultUserAgent = ANDROID_USER_AGENT

    /**
     * İndirme için ayarlanmış istemci.
     *
     * [useHttp2] kapalıyken yalnızca HTTP/1.1 kullanılır: her segment ayrı bir TCP bağlantısı açar.
     * HTTP/2'de tüm segmentler tek TCP bağlantısında çoğullanacağından çok bağlantının hız kazancı kaybolur.
     */
    fun newClient(
        useHttp2: Boolean = false,
        connectTimeoutSec: Long = 20,
        readTimeoutSec: Long = 30,
        maxConnectionsPerHost: Int = 64,
    ): OkHttpClient {
        val dispatcher = Dispatcher().apply {
            maxRequests = 256
            maxRequestsPerHost = maxConnectionsPerHost
        }
        return OkHttpClient.Builder()
            .dispatcher(dispatcher)
            .connectionPool(ConnectionPool(maxConnectionsPerHost, 5, TimeUnit.MINUTES))
            .protocols(if (useHttp2) listOf(Protocol.HTTP_2, Protocol.HTTP_1_1) else listOf(Protocol.HTTP_1_1))
            .connectTimeout(connectTimeoutSec, TimeUnit.SECONDS)
            .readTimeout(readTimeoutSec, TimeUnit.SECONDS)
            .writeTimeout(readTimeoutSec, TimeUnit.SECONDS)
            .callTimeout(0, TimeUnit.SECONDS)
            .followRedirects(true)
            .followSslRedirects(true)
            .retryOnConnectionFailure(true)
            .build()
    }

    fun requestBuilder(url: String, options: RequestOptions): Request.Builder = requestBuilder(url.toHttpUrl(), options)

    fun requestBuilder(url: HttpUrl, options: RequestOptions): Request.Builder {
        val b = Request.Builder().url(url)
        b.header("User-Agent", options.userAgent?.takeIf { it.isNotBlank() } ?: defaultUserAgent)
        // Sıkıştırma kapalı: aksi halde boyut ve bayt konumları gerçek dosyayla uyuşmaz.
        b.header("Accept-Encoding", "identity")
        b.header("Accept", "*/*")
        options.referer?.takeIf { it.isNotBlank() }?.let { b.header("Referer", it) }
        options.cookies?.takeIf { it.isNotBlank() }?.let { b.header("Cookie", it) }
        options.basicAuth?.takeIf { it.contains(':') }?.let {
            b.header("Authorization", Credentials.basic(it.substringBefore(':'), it.substringAfter(':')))
        }
        for ((k, v) in options.headers) {
            if (k.isNotBlank()) b.header(k.trim(), v.trim())
        }
        return b
    }

    /** OkHttp çağrısını iptal edilebilir şekilde askıya alır. */
    suspend fun Call.await(): Response = suspendCancellableCoroutine { cont ->
        cont.invokeOnCancellation { runCatching { cancel() } }
        enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                if (cont.isActive) cont.resumeWithException(e)
            }

            override fun onResponse(call: Call, response: Response) {
                if (cont.isActive) cont.resume(response) else response.close()
            }
        })
    }

    /** "bytes 0-99/1000" → (0, 99, 1000). Toplam bilinmiyorsa -1. */
    fun parseContentRange(header: String?): Triple<Long, Long, Long>? {
        if (header == null) return null
        val m = Regex("""bytes\s+(\d+)-(\d+)/(\d+|\*)""", RegexOption.IGNORE_CASE).find(header) ?: return null
        val total = m.groupValues[3].let { if (it == "*") -1L else it.toLongOrNull() ?: -1L }
        return Triple(m.groupValues[1].toLong(), m.groupValues[2].toLong(), total)
    }

    /**
     * Hata yanıtını açıklar: "HTTP 429 Too Many Requests: <sunucunun kısa metni>".
     * Gövde yalnızca küçük ve metin ise okunur (çoğu sunucu sebebini buraya yazar).
     */
    fun describe(resp: Response): String {
        val head = "HTTP ${resp.code} ${resp.message}".trim()
        val type = resp.header("Content-Type").orEmpty().lowercase()
        val textual = type.startsWith("text/") || type.contains("json") || type.contains("xml")
        val length = resp.body.contentLength()
        if (!textual || length > 4096) return head
        val text = runCatching { resp.peekBody(2048).string() }.getOrNull()
            ?.replace(Regex("<[^>]+>"), " ")
            ?.replace(Regex("\\s+"), " ")
            ?.trim()
            ?.take(300)
        return if (text.isNullOrEmpty()) head else "$head: $text"
    }

    /** Yanıt, Cloudflare'in tarayıcıda çözülmesi gereken robot doğrulama sayfası mı? */
    fun isChallenge(resp: Response): Boolean {
        if (resp.header("cf-mitigated").equals("challenge", ignoreCase = true)) return true
        if (resp.code !in CHALLENGE_CODES) return false
        if (!resp.header("Server").orEmpty().contains("cloudflare", ignoreCase = true)) return false
        if (!resp.header("Content-Type").orEmpty().contains("html", ignoreCase = true)) return false
        val body = runCatching { resp.peekBody(32 * 1024).string() }.getOrNull() ?: return false
        return CHALLENGE_MARKERS.any { body.contains(it) }
    }

    private val CHALLENGE_CODES = setOf(403, 429, 503)
    private val CHALLENGE_MARKERS = listOf("challenge-platform", "cf-chl-", "cf_chl_", "Just a moment...")

    /** "Retry-After: 60" ya da HTTP tarihi → bekleme süresi (ms). */
    fun retryAfterMs(header: String?): Long? {
        val value = header?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        value.toLongOrNull()?.let { return (it * 1000).coerceAtLeast(0) }
        return runCatching {
            val date = java.time.ZonedDateTime.parse(value, java.time.format.DateTimeFormatter.RFC_1123_DATE_TIME)
            (date.toInstant().toEpochMilli() - System.currentTimeMillis()).coerceAtLeast(0)
        }.getOrNull()
    }

    fun isStrongEtag(etag: String?): Boolean = etag != null && etag.isNotBlank() && !etag.startsWith("W/")
}
