package dev.saganak.desktop

import androidx.compose.foundation.background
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
import androidx.compose.material.icons.filled.Download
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
import androidx.compose.ui.Modifier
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
import dev.saganak.engine.UrlPatterns
import dev.saganak.resources.*
import dev.saganak.resources.Res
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
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource
import java.io.File
import java.nio.channels.FileChannel
import java.nio.channels.FileLock
import java.nio.file.StandardOpenOption
import javax.swing.UIManager
import kotlin.system.exitProcess

enum class Section(val label: StringResource, val icon: ImageVector) {
    DOWNLOADS(Res.string.settings_downloads, Icons.Outlined.Download),
    STATS(Res.string.settings_stats, Icons.Outlined.Insights),
    LOGS(Res.string.settings_logs, Icons.AutoMirrored.Outlined.ReceiptLong),
    SETTINGS(Res.string.settings, Icons.Outlined.Settings),
}

/** İkinci bir kopya aynı veritabanlarına yazmasın diye veri klasöründe kilit tutulur. */
private fun lockInstance(dir: File): FileLock? {
    dir.mkdirs()
    val channel = FileChannel.open(File(dir, "instance.lock").toPath(), StandardOpenOption.CREATE, StandardOpenOption.WRITE)
    return runCatching { channel.tryLock() }.getOrNull() ?: run { channel.close(); null }
}

fun main(args: Array<String>) {
    val lock = lockInstance(Dirs.data)
    if (lock == null) {
        System.err.println("Sağanak zaten çalışıyor")
        exitProcess(0)
    }
    runCatching { UIManager.setLookAndFeel(UIManager.getSystemLookAndFeelClassName()) }

    val services = DesktopApp()
    val ui = DesktopPlatformUi(services)
    DesktopPlatformUi.applyLanguage(ui.currentLanguage())
    val vm = services.run { MainViewModel(controller, prefs, logger, repository, stats) }
    UrlPatterns.extractUrls(args.joinToString("\n")).takeIf { it.isNotEmpty() }?.let { vm.addRequest.value = it.joinToString("\n") }
    services.controller.rescheduleAlarms()
    services.controller.start()

    application {
        var visible by remember { mutableStateOf(true) }
        val settings by vm.settings.collectAsState()
        val state = rememberWindowState(size = DpSize(1180.dp, 760.dp))
        val tray = isTraySupported

        if (tray) {
            Tray(
                state = services.trayState,
                icon = rememberVectorPainter(Icons.Filled.Download),
                tooltip = "Sağanak",
                onAction = { visible = true },
                menu = {
                    Item(stringResource(Res.string.tray_show), onClick = { visible = true })
                    Item(stringResource(Res.string.tray_quit), onClick = ::exitApplication)
                },
            )
        }

        Window(
            onCloseRequest = { if (tray) visible = false else exitApplication() },
            visible = visible,
            state = state,
            title = "Sağanak",
        ) {
            window.minimumSize = java.awt.Dimension(720, 480)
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

@Composable
fun App(vm: MainViewModel, ui: DesktopPlatformUi, initialSelection: Long? = null) {
    var section by remember { mutableStateOf(Section.DOWNLOADS) }
    var selected by remember { mutableStateOf(initialSelection) }
    var logFor by remember { mutableStateOf<Long?>(null) }
    var settingsPage by remember { mutableStateOf<SettingsCategory?>(null) }
    val addRequest by vm.addRequest.collectAsState()
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(Unit) { ui.messages.collect { snackbar.showSnackbar(it) } }

    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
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
                                onOpenDetail = { selected = it; logFor = null },
                                onOpenSettings = { section = Section.SETTINGS; settingsPage = null },
                                onOpenStats = { section = Section.STATS },
                                onAdd = { vm.addRequest.value = it ?: "" },
                            )
                        }
                        VerticalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f))
                        Box(Modifier.weight(1f).fillMaxHeight()) {
                            val id = selected
                            when {
                                id == null -> Placeholder(stringResource(Res.string.desktop_select_download))
                                logFor == id -> LogScreen(vm, id) { logFor = null }
                                else -> key(id) {
                                    DetailScreen(
                                        vm, id,
                                        onOpenLog = { logFor = id },
                                        onVerify = { ui.toast(str(Res.string.verify_unavailable)) },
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
    addRequest?.let { text -> AddSheet(vm, text) { vm.addRequest.value = null } }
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
