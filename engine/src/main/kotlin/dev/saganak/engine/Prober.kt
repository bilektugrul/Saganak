package dev.saganak.engine

import dev.saganak.engine.Http.await
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Response
import java.io.IOException

/**
 * Bir URL'yi indirmeden önce analiz eder.
 *
 * Yöntem: `Range: bytes=0-` ile GET gönderilir ve gövde okunmadan kapatılır.
 *  - 206 + Content-Range → Range destekleniyor (devam ettirilebilir).
 *  - 200 → Sunucu aralığı yok saydı. Accept-Ranges başlığına güvenilmez; `bytes=1-1` ile ikinci kez doğrulanır.
 * HEAD kullanılmaz: birçok CDN ve imzalı URL HEAD'e farklı (ya da hatalı) yanıt verir.
 */
class Prober(private val client: OkHttpClient) {

    suspend fun probe(url: String, options: RequestOptions = RequestOptions()): ProbeResult =
        withContext(Dispatchers.IO) { probeBlocking(url, options) }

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
            val length = resp.body.contentLength()
            val acceptRanges = resp.header("Accept-Ranges")?.lowercase()
            val support = when {
                acceptRanges == "none" -> ResumeSupport.NOT_SUPPORTED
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
        if (resp.code >= 400) {
            throw DownloadError.Http(resp.code, "HTTP ${resp.code} ${resp.message}".trim())
        }
    }
}
