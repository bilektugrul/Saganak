package dev.saganak.ui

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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.R

/** Doğrulamadan sonra tarayıcının indirmeye başladığı adres (yoksa null), çerezleri ve tarayıcı kimliği. */
data class VerifyResult(val url: String?, val cookies: String, val userAgent: String)

/** Var olan bir indirmenin doğrulaması: sonuç indirmeye aktarılır ve indirme sürer. */
@Composable
fun VerifyScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    if (item == null) {
        LaunchedEffect(Unit) { onBack() }
        return
    }
    VerifyPage(item.finalUrl ?: item.url, onResult = {
        vm.applyVerification(id, it.cookies, it.userAgent)
        onBack()
    }, onBack = onBack)
}

/**
 * Adresi uygulama içi tarayıcıda açar; kullanıcı Cloudflare doğrulamasını kendisi geçer. Sayfa doğrulamadan sonra
 * bir dosya indirmeye başlarsa (doğrudan ya da yönlendirmeyle) o adresle birlikte kendiliğinden dönülür.
 */
@SuppressLint("SetJavaScriptEnabled")
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VerifyPage(url: String, onResult: (VerifyResult) -> Unit, onBack: () -> Unit) {
    var loading by remember { mutableStateOf(true) }
    var webView by remember { mutableStateOf<WebView?>(null) }
    var finished by remember { mutableStateOf(false) }
    val finish = { target: String? ->
        if (!finished) {
            finished = true
            webView?.stopLoading()
            val cookies = CookieManager.getInstance().getCookie(target ?: webView?.url ?: url).orEmpty()
            onResult(VerifyResult(target, cookies, webView?.settings?.userAgentString.orEmpty()))
        }
    }
    DisposableEffect(Unit) {
        onDispose {
            CookieManager.getInstance().flush()
            webView?.destroy()
        }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.verify_title)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.action_back)) } },
                actions = { TextButton(onClick = { finish(null) }) { Text(stringResource(R.string.verify_done)) } },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            Text(
                stringResource(R.string.verify_hint),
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
                            override fun onPageFinished(view: WebView, url: String?) { loading = false }
                        }
                        // Tarayıcı dosyayı indirmez; adresi ve çerezleri alıp indirmeyi biz yaparız.
                        setDownloadListener { target, _, _, _, _ -> finish(target) }
                        loadUrl(url)
                        webView = this
                    }
                },
            )
        }
    }
}
