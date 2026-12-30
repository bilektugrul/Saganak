package dev.saganak

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.toMutableStateList
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import dev.saganak.core.str
import dev.saganak.engine.UrlPatterns
import dev.saganak.service.LinkReceiverService
import dev.saganak.ui.TorrentText
import dev.saganak.ui.TorrentAddSheet
import dev.saganak.ui.AddRequest
import dev.saganak.ui.AddSheet
import dev.saganak.ui.CollectorDialog
import androidx.compose.runtime.collectAsState
import dev.saganak.ui.AndroidPlatformUi
import dev.saganak.ui.LocalPlatformUi
import dev.saganak.ui.DetailScreen
import dev.saganak.ui.LogScreen
import dev.saganak.ui.StatsScreen
import dev.saganak.ui.StreamScreen
import dev.saganak.ui.SourcesScreen
import dev.saganak.ui.VerifyScreen
import dev.saganak.ui.MainScreen
import dev.saganak.ui.MainViewModel
import dev.saganak.ui.Pages
import dev.saganak.ui.PauseConfirmDialog
import dev.saganak.ui.RecheckConfirmDialog
import dev.saganak.ui.RequestsScreen
import dev.saganak.ui.SendFilesSheet
import dev.saganak.ui.SendRefusals
import dev.saganak.ui.SettingsCategory
import dev.saganak.ui.SettingsCategoryScreen
import dev.saganak.ui.SettingsHomeScreen
import dev.saganak.ui.theme.SaganakTheme
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {

    internal val vm: MainViewModel by viewModels {
        viewModelFactory { initializer { app.run { MainViewModel(controller, prefs, logger) } } }
    }
    private val platformUi by lazy { AndroidPlatformUi(this, app.storage, app.scheduler, app.logger) }
    private val openDetail = mutableStateListOf<Long>()
    /** What a notification asked to show. */
    internal val openScreen = MutableStateFlow<Screen?>(null)

    override fun attachBaseContext(newBase: Context) {
        super.attachBaseContext(AppLanguage.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) handleIntent(intent)

        setContent {
            val settings by vm.settings.collectAsStateWithLifecycle()
            val addRequest by vm.addRequest.collectAsStateWithLifecycle()
            val stack = rememberSaveable(
                saver = listSaver<SnapshotStateList<Screen>, Screen>(save = { it.toList() }, restore = { it.toMutableStateList() }),
            ) { mutableStateListOf<Screen>(Screen.Main) }
            LaunchedEffect(Unit) {
                snapshotFlow { openDetail.toList() }.collect { ids ->
                    if (ids.isEmpty()) return@collect
                    openDetail.clear()
                    ids.forEach { id -> if (stack.last() != Screen.Detail(id)) stack.add(Screen.Detail(id)) }
                }
            }
            LaunchedEffect(Unit) {
                openScreen.filterNotNull().collect { screen ->
                    openScreen.value = null
                    if (stack.last() == screen) return@collect
                    if (screen == Screen.Main) {
                        while (stack.size > 1) stack.removeAt(stack.lastIndex)
                        return@collect
                    }
                    if (stack.last() is Screen.Requests && screen is Screen.Requests) stack.removeAt(stack.lastIndex)
                    stack.add(screen)
                }
            }

            CompositionLocalProvider(LocalPlatformUi provides platformUi) {
            SaganakTheme(settings) {
                Pages(stack) { screen ->
                    val open: (Screen) -> Unit = { if (stack.last() == screen) stack.add(it) }
                    val back: () -> Unit = { if (stack.size > 1 && stack.last() == screen) stack.removeAt(stack.lastIndex) }
                    when (screen) {
                        Screen.Main -> MainScreen(
                            vm = vm,
                            onOpenDetail = { open(Screen.Detail(it)) },
                            onOpenSettings = { open(Screen.Settings) },
                            onOpenStats = { open(Screen.Stats) },
                            onOpenRequests = { open(Screen.Requests()) },
                            onAdd = { vm.addRequest.value = AddRequest(it.orEmpty()) },
                        )
                        is Screen.Detail -> DetailScreen(
                            vm, screen.id,
                            onOpenLog = { open(Screen.Logs(screen.id)) },
                            onVerify = { open(Screen.Verify(screen.id)) },
                            onOpenStream = { open(Screen.Stream(screen.id)) },
                            onOpenSources = { open(Screen.Sources(screen.id)) },
                            onOpenRules = { open(Screen.SettingsPage(SettingsCategory.SPEED, it)) },
                            onBack = back,
                        )
                        is Screen.Stream -> StreamScreen(vm, screen.id, back)
                        is Screen.Sources -> SourcesScreen(vm, screen.id, back)
                        Screen.Settings -> SettingsHomeScreen(
                            onBack = back,
                            onCategory = { open(if (it == SettingsCategory.LOGS) Screen.Logs(null) else Screen.SettingsPage(it)) },
                            onResult = { category, anchor -> open(Screen.SettingsPage(category, anchor)) },
                        )
                        is Screen.SettingsPage -> SettingsCategoryScreen(
                            vm, screen.category, screen.anchor,
                            onOpen = { open(Screen.SettingsPage(it)) },
                            onBack = back,
                        )
                        Screen.Stats -> StatsScreen(vm, back)
                        is Screen.Requests -> RequestsScreen(vm, screen.focus, back)
                        is Screen.Logs -> LogScreen(vm, screen.downloadId, back)
                        is Screen.Verify -> VerifyScreen(vm, screen.id, back)
                    }
                }
                vm.collecting.collectAsState().value?.let { page ->
                    CollectorDialog(vm, page) { vm.collecting.value = null }
                }
                addRequest?.let { request ->
                    key(request) {
                        if (TorrentText.isTorrent(request)) {
                            TorrentAddSheet(vm, request) { vm.torrentQueue.next() }
                        } else {
                            AddSheet(vm, request) { vm.torrentQueue.next() }
                        }
                    }
                }
                vm.filesToSend.collectAsState().value?.let { request -> key(request) { SendFilesSheet(vm, request) } }
                PauseConfirmDialog(vm)
                SendRefusals(vm)
                RecheckConfirmDialog(vm)
            }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        vm.controller.start()
        LinkReceiverService.sync(this)
    }

    override fun onStart() {
        super.onStart()
        app.uiVisible = true
        app.notifier.clearRequests()
        vm.controller.setVisible(true)
    }

    override fun onStop() {
        app.uiVisible = false
        vm.controller.setVisible(false)
        super.onStop()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        intent ?: return
        val openId = intent.getLongExtra(EXTRA_OPEN_ID, -1)
        // Files sent to devices have ids below -1.
        if (openId != -1L) {
            openDetail.add(openId)
            return
        }
        val request = intent.getLongExtra(EXTRA_OPEN_REQUEST, -1)
        if (request >= 0) {
            openScreen.value = Screen.Requests(request.takeIf { it > 0 })
            return
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_SENT, false)) {
            vm.showSent()
            openScreen.value = Screen.Main
            return
        }
        if (intent.getBooleanExtra(EXTRA_OPEN_REMOTE, false)) {
            openScreen.value = Screen.SettingsPage(SettingsCategory.REMOTE)
            return
        }
        if (shareToDevice(intent)) return
        val torrents = torrentFiles(intent)
        if (torrents.isNotEmpty()) {
            vm.torrentQueue.open(torrents.map { AddRequest(torrentBytes = it) })
            return
        }
        val text = when (intent.action) {
            Intent.ACTION_VIEW -> intent.dataString
            Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)
            else -> null
        } ?: return
        TorrentText.split(AddRequest(text))?.let { requests ->
            vm.torrentQueue.open(requests)
            return
        }
        val urls = UrlPatterns.extractUrls(text)
        if (urls.isNotEmpty()) vm.addRequest.value = AddRequest(urls.joinToString("\n"))
    }

    /** Files shared through "Send to device"; false for anything else. */
    private fun shareToDevice(intent: Intent): Boolean {
        if (intent.component?.className != SHARE_TO_DEVICE) return false
        val uris = sharedUris(intent)
        if (uris.isEmpty()) return false
        vm.viewModelScope.launch {
            val files = app.sharedFiles.hold(uris) { platformUi.toast(str(it)) }
            if (files.isNotEmpty()) vm.askWhereTo(files, null)
        }
        return true
    }

    private fun sharedUris(intent: Intent): List<Uri> {
        val stream = Intent.EXTRA_STREAM
        return when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, stream, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(intent, stream, Uri::class.java).orEmpty()
            else -> emptyList()
        }
    }

    /** The bytes of the .torrent files another app opened or shared with Sağanak; empty for anything else. */
    private fun torrentFiles(intent: Intent): List<ByteArray> {
        val uris = if (intent.action == Intent.ACTION_VIEW) listOfNotNull(intent.data) else sharedUris(intent)
        return uris.mapNotNull { torrentFile(intent, it) }
    }

    private fun torrentFile(intent: Intent, uri: Uri): ByteArray? {
        if (uri.scheme != "content" && uri.scheme != "file") return null
        val type = intent.type ?: contentResolver.getType(uri)
        val named = uri.lastPathSegment?.endsWith(".torrent", ignoreCase = true) == true
        if (type != "application/x-bittorrent" && !named) return null
        return runCatching {
            contentResolver.openInputStream(uri)?.use { input ->
                val out = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buffer)
                    if (n < 0) break
                    out.write(buffer, 0, n)
                    if (out.size() > MAX_TORRENT_BYTES) return@use null
                }
                out.toByteArray()
            }
        }.getOrNull()
    }

    internal sealed interface Screen : java.io.Serializable {
        data object Main : Screen
        data class Detail(val id: Long) : Screen
        data object Settings : Screen
        data object Stats : Screen
        data class Requests(val focus: Long? = null) : Screen
        data class SettingsPage(val category: SettingsCategory, val anchor: String? = null) : Screen
        data class Logs(val downloadId: Long?) : Screen
        data class Verify(val id: Long) : Screen
        data class Stream(val id: Long) : Screen
        data class Sources(val id: Long) : Screen
    }

    companion object {
        /** The share target for paired devices, an alias of this activity. */
        const val SHARE_TO_DEVICE = "dev.saganak.ShareToDevice"
        const val EXTRA_OPEN_ID = "open_id"
        /** The request to show, 0 for just the list. */
        const val EXTRA_OPEN_REQUEST = "open_request"
        const val EXTRA_OPEN_REMOTE = "open_remote"
        const val EXTRA_OPEN_SENT = "open_sent"
        private const val MAX_TORRENT_BYTES = 32 * 1024 * 1024
    }
}
