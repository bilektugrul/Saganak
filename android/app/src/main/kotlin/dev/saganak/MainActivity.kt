package dev.saganak

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.toMutableStateList
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.engine.UrlPatterns
import dev.saganak.service.LinkReceiverService
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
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
import dev.saganak.ui.PauseConfirmDialog
import dev.saganak.ui.SettingsCategory
import dev.saganak.ui.SettingsCategoryScreen
import dev.saganak.ui.SettingsHomeScreen
import dev.saganak.ui.theme.SaganakTheme

class MainActivity : ComponentActivity() {

    private val vm: MainViewModel by viewModels {
        viewModelFactory { initializer { app.run { MainViewModel(controller, prefs, logger) } } }
    }
    private val platformUi by lazy { AndroidPlatformUi(this, app.storage, app.scheduler, app.logger) }
    private val openDetail = mutableStateListOf<Long>()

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
            val saved = rememberSaveableStateHolder()
            val kept = remember { mutableSetOf<String>() }
            LaunchedEffect(Unit) {
                snapshotFlow { stack.map { it.toString() }.toSet() }.collect { open ->
                    (kept - open).forEach(saved::removeState)
                    kept.retainAll(open)
                }
            }
            // Links from the computer are shown if no add screen is open.
            LaunchedEffect(Unit) {
                lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                    combine(app.incoming, vm.addRequest) { incoming, open -> incoming.takeIf { open == null } }
                        .filterNotNull()
                        .collect { request ->
                            app.incoming.value = null
                            app.notifier.clearLinksReceived()
                            vm.torrentQueue.open(TorrentText.split(request) ?: listOf(request))
                        }
                }
            }
            LaunchedEffect(Unit) {
                snapshotFlow { openDetail.toList() }.collect { ids ->
                    if (ids.isEmpty()) return@collect
                    openDetail.clear()
                    ids.forEach { id -> if (stack.last() != Screen.Detail(id)) stack.add(Screen.Detail(id)) }
                }
            }

            CompositionLocalProvider(LocalPlatformUi provides platformUi) {
            SaganakTheme(settings) {
                BackHandler(stack.size > 1) { stack.removeAt(stack.lastIndex) }
                AnimatedContent(stack.last(), transitionSpec = { fadeIn() togetherWith fadeOut() }, label = "nav") { screen ->
                    kept += screen.toString()
                    saved.SaveableStateProvider(screen.toString()) {
                    when (screen) {
                        Screen.Main -> MainScreen(
                            vm = vm,
                            onOpenDetail = { stack.add(Screen.Detail(it)) },
                            onOpenSettings = { stack.add(Screen.Settings) },
                            onOpenStats = { stack.add(Screen.Stats) },
                            onAdd = { vm.addRequest.value = AddRequest(it.orEmpty()) },
                        )
                        is Screen.Detail -> DetailScreen(
                            vm, screen.id,
                            onOpenLog = { stack.add(Screen.Logs(screen.id)) },
                            onVerify = { stack.add(Screen.Verify(screen.id)) },
                            onOpenStream = { stack.add(Screen.Stream(screen.id)) },
                            onOpenSources = { stack.add(Screen.Sources(screen.id)) },
                        ) { stack.removeAt(stack.lastIndex) }
                        is Screen.Stream -> StreamScreen(vm, screen.id) { stack.removeAt(stack.lastIndex) }
                        is Screen.Sources -> SourcesScreen(vm, screen.id) { stack.removeAt(stack.lastIndex) }
                        Screen.Settings -> SettingsHomeScreen(
                            onBack = { stack.removeAt(stack.lastIndex) },
                            onCategory = { stack.add(if (it == SettingsCategory.LOGS) Screen.Logs(null) else Screen.SettingsPage(it)) },
                            onResult = { category, anchor -> stack.add(Screen.SettingsPage(category, anchor)) },
                        )
                        is Screen.SettingsPage -> SettingsCategoryScreen(
                            vm, screen.category, screen.anchor,
                            onOpen = { stack.add(Screen.SettingsPage(it)) },
                        ) { stack.removeAt(stack.lastIndex) }
                        Screen.Stats -> StatsScreen(vm) { stack.removeAt(stack.lastIndex) }
                        is Screen.Logs -> LogScreen(vm, screen.downloadId) { stack.removeAt(stack.lastIndex) }
                        is Screen.Verify -> VerifyScreen(vm, screen.id) { stack.removeAt(stack.lastIndex) }
                    }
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
                PauseConfirmDialog(vm)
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
        if (openId >= 0) {
            openDetail.add(openId)
            return
        }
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

    /** The bytes of the .torrent files another app opened or shared with Sağanak; empty for anything else. */
    private fun torrentFiles(intent: Intent): List<ByteArray> {
        val stream = Intent.EXTRA_STREAM
        val uris = when (intent.action) {
            Intent.ACTION_VIEW -> listOfNotNull(intent.data)
            Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, stream, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE -> IntentCompat.getParcelableArrayListExtra(intent, stream, Uri::class.java).orEmpty()
            else -> emptyList()
        }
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

    private sealed interface Screen : java.io.Serializable {
        data object Main : Screen
        data class Detail(val id: Long) : Screen
        data object Settings : Screen
        data object Stats : Screen
        data class SettingsPage(val category: SettingsCategory, val anchor: String? = null) : Screen
        data class Logs(val downloadId: Long?) : Screen
        data class Verify(val id: Long) : Screen
        data class Stream(val id: Long) : Screen
        data class Sources(val id: Long) : Screen
    }

    companion object {
        const val EXTRA_OPEN_ID = "open_id"
        private const val MAX_TORRENT_BYTES = 32 * 1024 * 1024
    }
}
