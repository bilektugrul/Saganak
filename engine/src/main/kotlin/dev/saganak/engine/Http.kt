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

    /** For servers that cut connections carrying a browser identity but not shaking hands like a browser. */
    const val NEUTRAL_USER_AGENT = "Saganak"

    /** Used when no default is chosen in settings; on desktop it becomes the Windows identity. */
    @Volatile var platformUserAgent = ANDROID_USER_AGENT

    /** Sent when a request names no identity; follows the default in settings. */
    @Volatile var defaultUserAgent = ANDROID_USER_AGENT

    /**
     * A client tuned for downloading.
     *
     * With [useHttp2] off only HTTP/1.1 is used: each segment opens its own TCP connection.
     * With HTTP/2 all segments would be multiplexed over one TCP connection, losing the speed gain of many connections.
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
        // Compression off: otherwise sizes and byte positions wouldn't match the real file.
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

    /** Suspends on an OkHttp call in a cancellable way. */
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

    /** "bytes 0-99/1000" → (0, 99, 1000). Total is -1 if unknown. */
    fun parseContentRange(header: String?): Triple<Long, Long, Long>? {
        if (header == null) return null
        val m = Regex("""bytes\s+(\d+)-(\d+)/(\d+|\*)""", RegexOption.IGNORE_CASE).find(header) ?: return null
        val total = m.groupValues[3].let { if (it == "*") -1L else it.toLongOrNull() ?: -1L }
        return Triple(m.groupValues[1].toLong(), m.groupValues[2].toLong(), total)
    }

    /**
     * Describes an error response: "HTTP 429 Too Many Requests: <the server's short text>".
     * The body is read only if it's small and text (most servers write the reason there).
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

    /** Is the response a Cloudflare bot check page that must be solved in a browser? */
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

    /** "Retry-After: 60" or an HTTP date → wait time (ms). */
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
