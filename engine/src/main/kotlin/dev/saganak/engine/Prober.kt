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
 * Analyses a URL before downloading.
 *
 * Method: a GET with `Range: bytes=0-` is sent and closed without reading the body.
 *  - 206 + Content-Range → Range is supported (resumable).
 *  - 200 → The server ignored the range. Accept-Ranges isn't trusted; it's verified again with `bytes=1-1`.
 * HEAD isn't used: many CDNs and signed URLs answer HEAD differently (or wrongly).
 */
class Prober(private val client: OkHttpClient) {

    suspend fun probe(url: String, options: RequestOptions = RequestOptions()): ProbeResult = withContext(Dispatchers.IO) {
        try {
            probeBlocking(url, options)
        } catch (e: DownloadError.Http) {
            if (e.code != 401 && e.code != 403 || options.referer.isNullOrBlank()) throw e
            val result = try {
                probeBlocking(url, options.copy(referer = null))
            } catch (_: DownloadError) {
                throw e
            }
            result.copy(droppedReferer = true)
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
     * Some servers (e.g. Hetzner) close, without replying, connections that carry a browser identity but don't do a
     * browser-like TLS handshake. A failure to connect or a timeout isn't this.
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
                // Empty file or a server refusing the range: try without a range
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

            // 200: range ignored
            if (mime?.contains("html", true) == true) bounded(finalUrl, options)?.let { return it.copy(requestUrl = url) }
            val length = resp.body.contentLength()
            // Some servers saying "Accept-Ranges: none" still serve ranges; trust the actual request, not the header.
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

    /** If a server that returns a page when asked to the end serves the file in a bounded range, that file's details. */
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
            throw DownloadError.Network(e.message ?: "Could not connect", e)
        } catch (e: IllegalArgumentException) {
            throw DownloadError.Unknown("Invalid URL: $url", e)
        }
    }

    private fun throwIfError(resp: Response) {
        val code = resp.code
        if (code >= 400 && Http.isChallenge(resp)) throw DownloadError.Challenge(code, "HTTP $code: Cloudflare bot check")
        if (code == 408 || code == 425 || code == 429 || code in 500..599) {
            val wait = Http.retryAfterMs(resp.header("Retry-After")) ?: 0
            throw DownloadError.Network(Http.describe(resp), httpCode = code, retryAfterMs = wait)
        }
        if (code >= 400) {
            throw DownloadError.Http(code, Http.describe(resp))
        }
    }
}
