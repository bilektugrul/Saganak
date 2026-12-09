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
import kotlinx.coroutines.delay

/**
 * İndirme adresini uygulama içi tarayıcıda açar; kullanıcı Cloudflare doğrulamasını kendisi geçer.
 * Doğrulama verdiği çerez ve tarayıcı kimliği indirmeye aktarılır.
 */
@SuppressLint("SetJavaScriptEnabled")
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VerifyScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    if (item == null) {
        LaunchedEffect(Unit) { onBack() }
        return
    }
    val url = item.finalUrl ?: item.url
    var loading by remember { mutableStateOf(true) }
    var webView by remember { mutableStateOf<WebView?>(null) }
    var finished by remember { mutableStateOf(false) }
    val finish = {
        if (!finished) {
            finished = true
            val cookies = CookieManager.getInstance().getCookie(url).orEmpty()
            val agent = webView?.settings?.userAgentString.orEmpty()
            vm.applyVerification(id, cookies, agent)
            onBack()
        }
    }
    // Doğrulama geçilince Cloudflare "cf_clearance" çerezini verir; o an kendiliğinden dönülür.
    LaunchedEffect(url) {
        while (!finished) {
            delay(700)
            val cookies = CookieManager.getInstance().getCookie(url).orEmpty()
            if (cookies.split(';').any { it.trim().startsWith("cf_clearance=") } && !loading) finish()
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
                actions = { TextButton(onClick = finish) { Text(stringResource(R.string.verify_done)) } },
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
                        // Doğrulama geçilince adres dosyanın kendisini vermeye başlar; tarayıcı indirmez, biz devralırız.
                        setDownloadListener { _, _, _, _, _ -> finish() }
                        loadUrl(url)
                        webView = this
                    }
                },
            )
        }
    }
}
