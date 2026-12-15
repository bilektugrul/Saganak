package dev.saganak.desktop

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.draganddrop.dragAndDropTarget
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ReceiptLong
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.Insights
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draganddrop.DragAndDropEvent
import androidx.compose.ui.draganddrop.DragAndDropTarget
import androidx.compose.ui.draganddrop.awtTransferable
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.isCtrlPressed
import androidx.compose.ui.input.key.isMetaPressed
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.rememberVectorPainter
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Tray
import androidx.compose.ui.window.Window
import androidx.compose.ui.window.application
import androidx.compose.ui.window.isTraySupported
import androidx.compose.ui.window.rememberWindowState
import dev.saganak.core.str
import dev.saganak.engine.Http
import dev.saganak.engine.UrlPatterns
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.core.addRequestOf
import dev.saganak.ui.AddRequest
import dev.saganak.ui.AddSheet
import dev.saganak.ui.DetailScreen
import dev.saganak.ui.LocalPlatformUi
import dev.saganak.ui.LogScreen
import dev.saganak.ui.MainScreen
import dev.saganak.ui.MainViewModel
import dev.saganak.ui.PauseConfirmDialog
import dev.saganak.ui.SettingsCategory
import dev.saganak.ui.SettingsCategoryScreen
import dev.saganak.ui.SettingsHomeScreen
import dev.saganak.ui.StatsScreen
import dev.saganak.ui.StreamScreen
import dev.saganak.ui.SourcesScreen
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource
import java.awt.datatransfer.DataFlavor
import java.io.File
import java.nio.channels.FileChannel
import java.nio.channels.FileLock
import java.nio.file.StandardOpenOption
import javax.swing.SwingUtilities
import javax.swing.UIManager
import kotlin.concurrent.thread
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlin.system.exitProcess

enum class Section(val label: StringResource, val icon: ImageVector) {
    DOWNLOADS(Res.string.settings_downloads, Icons.Outlined.Download),
    STATS(Res.string.settings_stats, Icons.Outlined.Insights),
    LOGS(Res.string.settings_logs, Icons.AutoMirrored.Outlined.ReceiptLong),
    SETTINGS(Res.string.settings, Icons.Outlined.Settings),
}

/** A lock is held in the data folder so a second copy doesn't write to the same databases. */
private fun lockInstance(dir: File): FileLock? {
    dir.mkdirs()
    val channel = FileChannel.open(File(dir, "instance.lock").toPath(), StandardOpenOption.CREATE, StandardOpenOption.WRITE)
    return runCatching { channel.tryLock() }.getOrNull() ?: run { channel.close(); null }
}

/** Links on the command line, or just a request to bring the window to front. */
private fun launchMessage(args: Array<String>): JsonObject {
    val urls = UrlPatterns.extractUrls(args.joinToString("\n"))
    return if (urls.isEmpty()) buildJsonObject { put("type", "show") }
    else buildJsonObject {
        put("type", "add")
        put("items", JsonArray(urls.map { url -> buildJsonObject { put("url", url) } }))
    }
}

fun main(args: Array<String>) {
    if ("--native-host" in args) {
        runNativeHost(Dirs.data, args)
        exitProcess(0)
    }
    val lock = lockInstance(Dirs.data)
    if (lock == null) {
        // The copy already open is brought to front and the links are forwarded to it.
        IpcClient.send(Dirs.data, launchMessage(args))
        exitProcess(0)
    }
    runCatching { UIManager.setLookAndFeel(UIManager.getSystemLookAndFeelClassName()) }
    Http.platformUserAgent = Http.WINDOWS_USER_AGENT

    val services = DesktopApp()
    val ui = DesktopPlatformUi(services)
    DesktopPlatformUi.applyLanguage(ui.currentLanguage())
    val vm = services.run { MainViewModel(controller, prefs, logger, repository, stats) }
    val visible = mutableStateOf(true)
    val raise = MutableSharedFlow<Unit>(extraBufferCapacity = 1)

    fun handle(msg: JsonObject) = SwingUtilities.invokeLater {
        val type = (msg["type"] as? JsonPrimitive)?.content
        if (type == "ping") return@invokeLater
        if (type == "add") addRequestOf(msg)?.let { vm.addRequest.value = it }
        if (type == "verified" && !BrowserVerifier.complete(msg)) return@invokeLater
        visible.value = true
        raise.tryEmit(Unit)
    }

    launchMessage(args).takeIf { (it["type"] as? JsonPrimitive)?.content == "add" }?.let { handle(it) }
    IpcServer(Dirs.data, ::handle).start()
    thread(isDaemon = true) { NativeHostRegistration.register(Dirs.data) }
    services.controller.rescheduleAlarms()
    services.controller.start()

    application {
        val settings by vm.settings.collectAsState()
        val state = rememberWindowState(size = DpSize(1180.dp, 760.dp))
        val tray = isTraySupported
        val icon = rememberVectorPainter(AppIcon)

        if (tray) {
            Tray(
                state = services.trayState,
                icon = icon,
                tooltip = "Sağanak",
                onAction = { visible.value = true },
                menu = {
                    Item(stringResource(Res.string.tray_show), onClick = { visible.value = true })
                    Item(stringResource(Res.string.tray_quit), onClick = ::exitApplication)
                },
            )
        }

        Window(
            onCloseRequest = { if (tray) visible.value = false else exitApplication() },
            visible = visible.value,
            state = state,
            title = "Sağanak",
            icon = icon,
            onKeyEvent = { shortcut(it, vm, ui) },
        ) {
            window.minimumSize = java.awt.Dimension(720, 480)
            LaunchedEffect(Unit) {
                raise.collect {
                    state.isMinimized = false
                    // Windows doesn't let a background window bring itself to front; a brief "always on top" gets around that.
                    window.isAlwaysOnTop = true
                    window.toFront()
                    window.isAlwaysOnTop = false
                    window.requestFocus()
                }
            }
            CompositionLocalProvider(LocalPlatformUi provides ui) {
                key(ui.languageVersion) {
                    SaganakTheme(settings) {
                        App(vm, ui)
                    }
                }
            }
        }
    }
}

/** Keys the focused component doesn't use; they don't work while typing in a text field. */
fun shortcut(e: KeyEvent, vm: MainViewModel, ui: DesktopPlatformUi): Boolean {
    if (e.type != KeyEventType.KeyDown) return false
    val ctrl = e.isCtrlPressed || e.isMetaPressed
    when {
        ctrl && e.key == Key.N -> vm.addRequest.value = AddRequest()
        ctrl && e.key == Key.V -> {
            val text = ui.clipboardText()?.takeIf { UrlPatterns.extractUrls(it).isNotEmpty() } ?: return false
            vm.addRequest.value = AddRequest(text)
        }
        ctrl && e.key == Key.A -> vm.selectAll()
        ctrl && e.key == Key.F -> vm.commands.tryEmit(MainViewModel.Command.SEARCH)
        e.key == Key.Delete -> vm.commands.tryEmit(MainViewModel.Command.DELETE_SELECTION)
        e.key == Key.Escape && vm.selection.value.isNotEmpty() -> vm.clearSelection()
        else -> return false
    }
    return true
}

/** Links in text or files dropped on the window; null if none. */
@OptIn(ExperimentalComposeUiApi::class)
fun droppedText(event: DragAndDropEvent): String? {
    val t = event.awtTransferable
    val text = when {
        t.isDataFlavorSupported(DataFlavor.javaFileListFlavor) ->
            (t.getTransferData(DataFlavor.javaFileListFlavor) as List<*>).filterIsInstance<File>()
                .filter { it.isFile && it.length() < 1_000_000 }
                .joinToString("\n") { runCatching { it.readText() }.getOrDefault("") }
        t.isDataFlavorSupported(DataFlavor.stringFlavor) -> t.getTransferData(DataFlavor.stringFlavor) as String
        else -> return null
    }
    return text.takeIf { UrlPatterns.extractUrls(it).isNotEmpty() }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun App(vm: MainViewModel, ui: DesktopPlatformUi, initialSelection: Long? = null) {
    var section by remember { mutableStateOf(Section.DOWNLOADS) }
    var selected by remember { mutableStateOf(initialSelection) }
    var logFor by remember { mutableStateOf<Long?>(null) }
    var streamFor by remember { mutableStateOf<Long?>(null) }
    var sourcesFor by remember { mutableStateOf<Long?>(null) }
    var verifyFor by remember { mutableStateOf<Long?>(null) }
    var settingsPage by remember { mutableStateOf<SettingsCategory?>(null) }
    val addRequest by vm.addRequest.collectAsState()
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(Unit) { ui.messages.collect { snackbar.showSnackbar(it) } }
    val drop = remember {
        object : DragAndDropTarget {
            override fun onDrop(event: DragAndDropEvent): Boolean {
                val text = droppedText(event) ?: return false
                vm.addRequest.value = AddRequest(text)
                return true
            }
        }
    }

    Surface(
        Modifier.fillMaxSize().dragAndDropTarget(shouldStartDragAndDrop = { true }, target = drop),
        color = MaterialTheme.colorScheme.background,
    ) {
        Box {
            Row {
                NavigationRail(
                    containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.padding(top = 8.dp),
                ) {
                    Section.entries.forEach { s ->
                        NavigationRailItem(
                            selected = section == s,
                            onClick = { section = s; if (s == Section.SETTINGS) settingsPage = null },
                            icon = { Icon(s.icon, null) },
                            label = { Text(stringResource(s.label)) },
                        )
                    }
                }
                when (section) {
                    Section.DOWNLOADS -> Row(Modifier.fillMaxSize()) {
                        Box(Modifier.width(460.dp).fillMaxHeight()) {
                            MainScreen(
                                vm = vm,
                                onOpenDetail = { selected = it; logFor = null; streamFor = null; sourcesFor = null },
                                onOpenSettings = { section = Section.SETTINGS; settingsPage = null },
                                onOpenStats = { section = Section.STATS },
                                onAdd = { vm.addRequest.value = AddRequest(it.orEmpty()) },
                            )
                        }
                        VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                        Box(Modifier.weight(1f).fillMaxHeight()) {
                            val id = selected
                            when {
                                id == null -> Placeholder(stringResource(Res.string.desktop_select_download))
                                logFor == id -> LogScreen(vm, id) { logFor = null }
                                streamFor == id -> StreamScreen(vm, id) { streamFor = null }
                                sourcesFor == id -> SourcesScreen(vm, id) { sourcesFor = null }
                                else -> key(id) {
                                    DetailScreen(
                                        vm, id,
                                        onOpenLog = { logFor = id },
                                        onVerify = { verifyFor = id },
                                        onOpenStream = { streamFor = id },
                                        onOpenSources = { sourcesFor = id },
                                    ) { selected = null }
                                }
                            }
                        }
                    }
                    Section.STATS -> StatsScreen(vm) { section = Section.DOWNLOADS }
                    Section.LOGS -> LogScreen(vm, null) { section = Section.DOWNLOADS }
                    Section.SETTINGS -> when (val page = settingsPage) {
                        null -> SettingsHomeScreen(
                            onBack = { section = Section.DOWNLOADS },
                            onCategory = { if (it == SettingsCategory.LOGS) section = Section.LOGS else settingsPage = it },
                        )
                        else -> SettingsCategoryScreen(vm, page) { settingsPage = null }
                    }
                }
            }
            SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).padding(16.dp))
        }
    }
    addRequest?.let { request -> AddSheet(vm, request, dialog = true) { vm.addRequest.value = null } }
    verifyFor?.let { id ->
        val item = vm.all.collectAsState().value.firstOrNull { it.id == id }
        if (item == null) verifyFor = null
        else ui.VerifyDialog(item.finalUrl ?: item.url, onResult = {
            vm.applyVerification(id, it.cookies, it.userAgent)
            verifyFor = null
        }, onDismiss = { verifyFor = null })
    }
    PauseConfirmDialog(vm)
}

@Composable
private fun Placeholder(text: String) {
    Column(
        Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Icon(Icons.Outlined.Download, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.outline)
        Spacer(Modifier.height(12.dp))
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}
