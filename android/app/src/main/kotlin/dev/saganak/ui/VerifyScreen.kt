package dev.saganak.ui

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource
import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.webkit.CookieManager
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.data.LogLevel
import dev.saganak.data.LogCategory
import dev.saganak.data.DownloadItem
import dev.saganak.core.Logger
import android.webkit.WebResourceResponse
import android.webkit.WebResourceRequest

private fun cookieNames(cookies: String): String =
    cookies.split(';').map { it.substringBefore('=').trim() }.filter { it.isNotEmpty() }.joinToString(", ").ifEmpty { "-" }

/** The address the browser started downloading after the check (null if none), its cookies and the browser identity. */

/** Checking an existing download: the result is passed to the download and it continues. */
@Composable
fun VerifyScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val onTop = LocalPageOnTop.current
    var opened by remember { mutableStateOf(onTop) }
    LaunchedEffect(onTop) { if (onTop) opened = true }
    if (!opened) return Surface(Modifier.fillMaxSize()) {}
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    if (item == null) {
        LaunchedEffect(Unit) { onBack() }
        return
    }
    VerifyPage(vm.logger, item.finalUrl ?: item.url, item, onResult = {
        vm.applyVerification(id, it.cookies, it.userAgent)
        onBack()
    }, onBack = onBack)
}

/**
 * Opens the address in the in-app browser; the user passes the Cloudflare check themselves. If the page starts
 * downloading a file after the check (directly or via a redirect), it returns automatically with that address.
 */
@SuppressLint("SetJavaScriptEnabled")
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VerifyPage(log: Logger, url: String, item: DownloadItem?, onResult: (VerifyResult) -> Unit, onBack: () -> Unit) {
    var loading by remember { mutableStateOf(true) }
    var webView by remember { mutableStateOf<WebView?>(null) }
    var finished by remember { mutableStateOf(false) }
    val finish = { target: String? ->
        if (!finished) {
            finished = true
            webView?.stopLoading()
            val cookies = CookieManager.getInstance().getCookie(target ?: webView?.url ?: url).orEmpty()
            val agent = webView?.settings?.userAgentString.orEmpty()
            log.log(
                LogLevel.INFO, LogCategory.HTTP,
                if (target != null) Res.string.log_verify_result_auto else Res.string.log_verify_result_manual,
                cookieNames(cookies), item = item, detail = listOfNotNull(target, agent).joinToString("\n"),
            )
            onResult(VerifyResult(target, cookies, agent))
        }
    }
    LaunchedEffect(Unit) {
        val known = cookieNames(CookieManager.getInstance().getCookie(url).orEmpty())
        log.log(LogLevel.INFO, LogCategory.HTTP, Res.string.log_verify_open, known, item = item, detail = url)
    }
    DisposableEffect(Unit) {
        onDispose {
            if (!finished) log.log(LogLevel.INFO, LogCategory.HTTP, Res.string.log_verify_closed, item = item)
            CookieManager.getInstance().flush()
            webView?.destroy()
        }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.verify_title)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                actions = { TextButton(onClick = { finish(null) }) { Text(stringResource(Res.string.verify_done)) } },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            Text(
                stringResource(Res.string.verify_hint),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
            if (loading) LinearProgressIndicator(Modifier.fillMaxWidth())
            AndroidView(
                modifier = Modifier.fillMaxSize(),
                factory = { context ->
                    WebView(context).apply {
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = true
                        CookieManager.getInstance().setAcceptCookie(true)
                        CookieManager.getInstance().setAcceptThirdPartyCookies(this, true)
                        webViewClient = object : WebViewClient() {
                            override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) { loading = true }
                            override fun onPageFinished(view: WebView, url: String?) {
                                loading = false
                                log.log(LogLevel.INFO, LogCategory.HTTP, Res.string.log_verify_page, view.title.orEmpty(), item = item, detail = url)
                            }

                            override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
                                if (!request.isForMainFrame) return
                                val challenge = response.responseHeaders.orEmpty().any { (k, v) -> k.equals("cf-mitigated", true) && v.equals("challenge", true) }
                                log.log(
                                    LogLevel.INFO, LogCategory.HTTP,
                                    if (challenge) Res.string.log_verify_challenge_page else Res.string.log_verify_http_error,
                                    response.statusCode, item = item, detail = request.url.toString(),
                                )
                            }
                        }
                        // The browser doesn't download the file; we take the address and cookies and do the download ourselves.
                        setDownloadListener { target, _, _, mime, length ->
                            log.log(
                                LogLevel.INFO, LogCategory.HTTP, Res.string.log_verify_download,
                                mime.orEmpty(), if (length > 0) log.bytes(length) else "?", item = item, detail = target,
                            )
                            finish(target)
                        }
                        loadUrl(url)
                        webView = this
                    }
                },
            )
        }
    }
}
