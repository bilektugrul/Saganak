package dev.saganak.engine

import dev.saganak.engine.Http.await
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Response
import java.io.IOException
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException

/**
 * Bir URL'yi indirmeden önce analiz eder.
 *
 * Yöntem: `Range: bytes=0-` ile GET gönderilir ve gövde okunmadan kapatılır.
 *  - 206 + Content-Range → Range destekleniyor (devam ettirilebilir).
 *  - 200 → Sunucu aralığı yok saydı. Accept-Ranges başlığına güvenilmez; `bytes=1-1` ile ikinci kez doğrulanır.
 * HEAD kullanılmaz: birçok CDN ve imzalı URL HEAD'e farklı (ya da hatalı) yanıt verir.
 */
class Prober(private val client: OkHttpClient) {

    suspend fun probe(url: String, options: RequestOptions = RequestOptions()): ProbeResult = withContext(Dispatchers.IO) {
        try {
            probeBlocking(url, options)
        } catch (e: DownloadError.Network) {
            if (!droppedBrowserAgent(e, options)) throw e
            val neutral = options.copy(userAgent = Http.NEUTRAL_USER_AGENT)
            val result = try {
                probeBlocking(url, neutral)
            } catch (_: DownloadError) {
                throw e
            }
            result.copy(userAgent = Http.NEUTRAL_USER_AGENT)
        }
    }

    /**
     * Bazı sunucular (ör. Hetzner) tarayıcı kimliğiyle gelen ama tarayıcı gibi TLS el sıkışması yapmayan bağlantıyı
     * yanıt vermeden kapatır. Bağlantı kurulamaması ya da zaman aşımı bu değildir.
     */
    private fun droppedBrowserAgent(e: DownloadError.Network, options: RequestOptions): Boolean {
        val agent = options.userAgent?.takeIf { it.isNotBlank() } ?: Http.defaultUserAgent
        val cause = e.cause
        return e.httpCode == 0 && agent.startsWith("Mozilla/") && cause is IOException &&
            cause !is ConnectException && cause !is SocketTimeoutException && cause !is UnknownHostException
    }

    private suspend fun probeBlocking(url: String, options: RequestOptions): ProbeResult {
        val first = execute(url, options, "bytes=0-")
        first.use { resp ->
            if (resp.code == 416) {
                // Boş dosya veya aralığı reddeden sunucu: aralıksız dene
                return probeWithoutRange(url, options)
            }
            throwIfError(resp)
            val finalUrl = resp.request.url.toString()
            val mime = resp.header("Content-Type")
            val name = FileNames.resolve(resp.header("Content-Disposition"), finalUrl, mime)
            val etag = resp.header("ETag")
            val lastModified = resp.header("Last-Modified")
            val encoding = resp.header("Content-Encoding")?.takeIf { !it.equals("identity", true) }

            if (resp.code == 206) {
                val range = Http.parseContentRange(resp.header("Content-Range"))
                val total = range?.third ?: -1L
                return ProbeResult(
                    requestUrl = url, finalUrl = finalUrl, httpCode = 206,
                    contentLength = total,
                    resumeSupport = if (range != null) ResumeSupport.SUPPORTED else ResumeSupport.UNKNOWN,
                    fileName = name, mimeType = mime, etag = etag, lastModified = lastModified,
                    contentEncoding = encoding,
                )
            }

            // 200: aralık yok sayıldı
            if (mime?.contains("html", true) == true) bounded(finalUrl, options)?.let { return it.copy(requestUrl = url) }
            val length = resp.body.contentLength()
            // "Accept-Ranges: none" diyen bazı sunucular yine de aralık verir; başlığa değil gerçek isteğe güvenilir.
            val support = when {
                length > 1 -> if (verifyRange(finalUrl, options)) ResumeSupport.SUPPORTED else ResumeSupport.NOT_SUPPORTED
                else -> ResumeSupport.NOT_SUPPORTED
            }
            return ProbeResult(
                requestUrl = url, finalUrl = finalUrl, httpCode = resp.code,
                contentLength = length, resumeSupport = support,
                fileName = name, mimeType = mime, etag = etag, lastModified = lastModified,
                contentEncoding = encoding,
            )
        }
    }

    private suspend fun probeWithoutRange(url: String, options: RequestOptions): ProbeResult {
        execute(url, options, null).use { resp ->
            throwIfError(resp)
            val finalUrl = resp.request.url.toString()
            val mime = resp.header("Content-Type")
            return ProbeResult(
                requestUrl = url, finalUrl = finalUrl, httpCode = resp.code,
                contentLength = resp.body.contentLength(),
                resumeSupport = ResumeSupport.NOT_SUPPORTED,
                fileName = FileNames.resolve(resp.header("Content-Disposition"), finalUrl, mime),
                mimeType = mime, etag = resp.header("ETag"), lastModified = resp.header("Last-Modified"),
                contentEncoding = resp.header("Content-Encoding"),
            )
        }
    }

    /** Sonuna kadar istenince sayfa veren sunucu sınırlı aralıkta dosyayı veriyorsa o dosyanın bilgisi. */
    private suspend fun bounded(url: String, options: RequestOptions): ProbeResult? = try {
        execute(url, options, "bytes=0-1023").use { resp ->
            val range = Http.parseContentRange(resp.header("Content-Range"))
            val mime = resp.header("Content-Type")
            if (resp.code != 206 || range == null || range.third <= 0 || mime?.contains("html", true) == true) return null
            val finalUrl = resp.request.url.toString()
            ProbeResult(
                requestUrl = url, finalUrl = finalUrl, httpCode = 206, contentLength = range.third,
                resumeSupport = ResumeSupport.SUPPORTED,
                fileName = FileNames.resolve(resp.header("Content-Disposition"), finalUrl, mime),
                mimeType = mime, etag = resp.header("ETag"), lastModified = resp.header("Last-Modified"),
                contentEncoding = null, boundedRanges = true,
            )
        }
    } catch (e: IOException) {
        null
    }

    private suspend fun verifyRange(url: String, options: RequestOptions): Boolean = try {
        execute(url, options, "bytes=1-1").use { it.code == 206 && Http.parseContentRange(it.header("Content-Range")) != null }
    } catch (e: IOException) {
        false
    }

    private suspend fun execute(url: String, options: RequestOptions, range: String?): Response {
        val builder = Http.requestBuilder(url, options)
        if (range != null) builder.header("Range", range)
        return try {
            client.newCall(builder.get().build()).await()
        } catch (e: IOException) {
            throw DownloadError.Network(e.message ?: "Bağlantı kurulamadı", e)
        } catch (e: IllegalArgumentException) {
            throw DownloadError.Unknown("Geçersiz URL: $url", e)
        }
    }

    private fun throwIfError(resp: Response) {
        val code = resp.code
        if (code >= 400 && Http.isChallenge(resp)) throw DownloadError.Challenge(code, "HTTP $code: Cloudflare robot doğrulaması")
        if (code == 408 || code == 425 || code == 429 || code in 500..599) {
            val wait = Http.retryAfterMs(resp.header("Retry-After")) ?: 0
            throw DownloadError.Network(Http.describe(resp), httpCode = code, retryAfterMs = wait)
        }
        if (code >= 400) {
            throw DownloadError.Http(code, Http.describe(resp))
        }
    }
}
