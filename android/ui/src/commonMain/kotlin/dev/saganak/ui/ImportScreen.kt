package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.ffi.FfiImportItem
import dev.saganak.core.ffi.FfiImportPlan
import dev.saganak.core.ffi.FfiImportResult
import dev.saganak.core.ffi.FfiImportSetting
import dev.saganak.core.ffi.FfiLastImport
import dev.saganak.core.plural
import dev.saganak.core.str
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

/** Brings in what other apps hold, from the files the user shows. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ImportScreen(vm: MainViewModel, onBack: () -> Unit) {
    val work = vm.importing
    val back = { if (!work.back()) onBack() }
    BackHandler(enabled = work.step != ImportStep.PICK && !work.busy && work.progress == null, onBack = back)
    LaunchedEffect(Unit) { work.refreshLast() }
    val title = when (work.step) {
        ImportStep.PICK -> stringResource(Res.string.import_title)
        ImportStep.TORRENTS -> if (work.flud) stringResource(Res.string.import_from, "Flud") else stringResource(Res.string.import_torrent_files)
        ImportStep.LIST -> if (work.app.isEmpty()) stringResource(Res.string.import_choose) else stringResource(Res.string.import_from, work.app)
        ImportStep.DONE -> stringResource(if (work.result?.stopped == true) Res.string.import_done_stopped else Res.string.import_done)
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = { IconButton(onClick = back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
        bottomBar = { BottomBar(vm, work, back, onBack) },
    ) { padding ->
        val inside = Modifier.padding(padding).fillMaxSize()
        when (work.step) {
            ImportStep.PICK -> PickPage(work, inside)
            ImportStep.TORRENTS -> TorrentsPage(work, inside)
            ImportStep.LIST -> work.plan?.let { ListPage(work, it, inside) }
            ImportStep.DONE -> work.result?.let { DonePage(work, it, inside) }
        }
    }
}

@Composable
private fun BottomBar(vm: MainViewModel, work: ImportWork, back: () -> Unit, close: () -> Unit) {
    val progress = work.progress
    val error = work.error
    if (!work.busy && progress == null && error == null && work.step == ImportStep.PICK) return
    Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (error != null) Text(error, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
        if (work.busy) {
            Text(stringResource(Res.string.import_reading), style = MaterialTheme.typography.bodyMedium)
            LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        if (progress != null) {
            val done = progress.done.toInt()
            val total = progress.total.toInt()
            Text(stringResource(Res.string.import_running, done, total), style = MaterialTheme.typography.bodyMedium)
            LinearProgressIndicator(progress = { if (total > 0) done.toFloat() / total else 0f }, modifier = Modifier.fillMaxWidth())
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End)) {
            when {
                progress != null -> TextButton(onClick = work::stop) { Text(stringResource(Res.string.import_stop)) }
                work.step == ImportStep.TORRENTS -> {
                    TextButton(onClick = back) { Text(stringResource(Res.string.action_back)) }
                    Button(onClick = work::showList, enabled = !work.busy && (work.torrents?.count ?: 0) > 0) { Text(stringResource(Res.string.action_next)) }
                }
                work.step == ImportStep.LIST -> {
                    val any = work.plan?.let { p -> p.items.any { it.ticked } || p.settings.any { it.on } } == true
                    TextButton(onClick = back) { Text(stringResource(Res.string.action_back)) }
                    Button(onClick = work::apply, enabled = !work.busy && any) { Text(stringResource(Res.string.import_start)) }
                }
                work.step == ImportStep.DONE -> {
                    val unfinished = work.result?.unfinished.orEmpty()
                    TextButton(onClick = back) { Text(stringResource(Res.string.action_close)) }
                    if (unfinished.isNotEmpty()) Button(onClick = {
                        vm.resume(unfinished)
                        work.reset()
                        close()
                    }) { Text(stringResource(Res.string.import_start_all)) }
                }
            }
        }
    }
}

@Composable
private fun Page(modifier: Modifier, content: @Composable ColumnScope.() -> Unit) = Column(
    modifier.verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 8.dp),
    verticalArrangement = Arrangement.spacedBy(14.dp),
    content = content,
)

@Composable
private fun Note(text: String) =
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun Heading(text: String) =
    Text(text, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.primary)

@Composable
private fun PickPage(work: ImportWork, modifier: Modifier) {
    val platform = LocalPlatformUi.current
    val openList = platform.rememberNamedPicker(MAX_LIST_BYTES, work::openList)
    val open = !work.busy
    Page(modifier) {
        Text(stringResource(Res.string.import_about), style = MaterialTheme.typography.bodyMedium)
        Heading(stringResource(Res.string.import_on_phone))
        NavRow("Flud", stringResource(Res.string.import_flud_desc), open) { work.askTorrents(true) }
        NavRow("Mister Download Manager", stringResource(Res.string.import_mdm_desc), open, openList)
        Heading(stringResource(Res.string.import_from_files))
        NavRow(stringResource(Res.string.import_torrent_files), stringResource(Res.string.import_torrent_files_desc), open) { work.askTorrents(false) }
        NavRow(stringResource(Res.string.import_list), stringResource(Res.string.import_list_desc), open, openList)
        Heading(stringResource(Res.string.import_on_computer))
        Note(stringResource(Res.string.import_on_computer_desc))
        work.last?.let { LastImport(work, it) }
    }
}

@Composable
private fun counts(torrents: Int, downloads: Int, settings: Int): List<String> = listOfNotNull(
    if (torrents > 0) pluralStringResource(Res.plurals.import_done_torrents, torrents, torrents) else null,
    if (downloads > 0) pluralStringResource(Res.plurals.import_done_downloads, downloads, downloads) else null,
    if (settings > 0) pluralStringResource(Res.plurals.import_done_settings, settings, settings) else null,
)

@Composable
private fun LastImport(work: ImportWork, last: FfiLastImport) {
    Heading(stringResource(Res.string.import_last))
    val parts = listOf(last.app).filter { it.isNotEmpty() } + counts(last.torrents.toInt(), last.downloads.toInt(), last.settings.toInt())
    if (parts.isNotEmpty()) Text(parts.joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
    UndoButton(work)
}

@Composable
private fun UndoButton(work: ImportWork) {
    val platform = LocalPlatformUi.current
    var ask by remember { mutableStateOf(false) }
    OutlinedButton(onClick = { ask = true }, enabled = !work.busy) { Text(stringResource(Res.string.import_undo)) }
    if (ask) AlertDialog(
        onDismissRequest = { ask = false },
        title = { Text(stringResource(Res.string.import_undo_title)) },
        text = { Text(stringResource(Res.string.import_undo_text)) },
        confirmButton = {
            TextButton(onClick = {
                ask = false
                work.undo { removed ->
                    platform.toast(if (removed == null) str(Res.string.import_undo_failed) else plural(Res.plurals.import_undone, removed, removed))
                }
            }) { Text(stringResource(Res.string.import_undo)) }
        },
        dismissButton = { TextButton(onClick = { ask = false }) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Step(number: Int, title: String, text: String, buttons: @Composable () -> Unit = {}) = DetailCard {
    CardTitle("$number. $title")
    Text(text, Modifier.padding(vertical = 6.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { buttons() }
}

@Composable
private fun FolderChooser(work: ImportWork, onDismiss: () -> Unit) {
    val platform = LocalPlatformUi.current
    val hideDefault = LocalSettings.current.hideDefaultFolder
    platform.LocationChooser(
        hideDefault = hideDefault,
        onChosen = { kind, dir ->
            onDismiss()
            work.showFolder(kind, platform.resolveDirRef(kind, dir, hideDefault))
        },
        onDismiss = onDismiss,
    )
}

@Composable
private fun TorrentsPage(work: ImportWork, modifier: Modifier) {
    val platform = LocalPlatformUi.current
    val (files, folder) = platform.rememberTorrentPickers(work.scope, work::reading, work::picked)
    var choosing by remember { mutableStateOf(false) }
    val picked = work.torrents
    val place = work.folder
    Page(modifier) {
        Step(
            1, stringResource(Res.string.import_step_torrents),
            stringResource(if (work.flud) Res.string.import_step_torrents_flud else Res.string.import_step_torrents_any),
        ) {
            OutlinedButton(onClick = files, enabled = !work.busy) { Text(stringResource(Res.string.import_choose_files)) }
            OutlinedButton(onClick = folder, enabled = !work.busy) { Text(stringResource(Res.string.import_choose_folder)) }
        }
        if (picked != null) Text(
            if (picked.count > 0) pluralStringResource(Res.plurals.import_found, picked.count, picked.count) else stringResource(Res.string.import_found_none),
            style = MaterialTheme.typography.bodyLarge,
        )
        if (picked != null && picked.left > 0) Note(pluralStringResource(Res.plurals.import_found_left, picked.left, picked.left))
        Step(
            2, stringResource(Res.string.import_step_folder),
            stringResource(if (work.flud) Res.string.import_step_folder_flud else Res.string.import_step_folder_any),
        ) {
            OutlinedButton(onClick = { choosing = true }, enabled = !work.busy) { Text(stringResource(Res.string.import_choose_folder)) }
            if (place != null) TextButton(onClick = work::forgetFolder, enabled = !work.busy) { Text(stringResource(Res.string.import_no_folder)) }
        }
        if (place != null) Text(platform.describeLocation(place.first, place.second), style = MaterialTheme.typography.bodyLarge)
        if (work.flud) Step(3, stringResource(Res.string.import_step_pause), stringResource(Res.string.import_step_pause_text))
    }
    if (choosing) FolderChooser(work) { choosing = false }
}

/** The title a setting has on its own page. */
private fun settingName(key: String): StringResource? = when (key) {
    "SPEED_LIMIT" -> Res.string.settings_global_limit
    "CONNECTIONS" -> Res.string.settings_default_connections
    "USER_AGENT" -> Res.string.settings_user_agents
    "CLIPBOARD" -> Res.string.settings_clipboard
    "DNS" -> Res.string.settings_dns_title
    "UP_LIMIT" -> Res.string.settings_torrent_upload_limit
    "SHARE_LIMITS" -> Res.string.torrent_share_limits
    "EXCLUDED_NAMES" -> Res.string.settings_torrent_excluded
    "EXTRA_TRACKERS" -> Res.string.settings_torrent_extra_trackers
    "PUBLIC_TRACKERS" -> Res.string.settings_torrent_public_trackers
    "IP_FILTER_URL" -> Res.string.settings_torrent_filter_url
    "INCOMING" -> Res.string.settings_torrent_incoming
    "DHT" -> Res.string.settings_torrent_dht
    "LSD" -> Res.string.settings_torrent_lsd
    "PROTOCOL" -> Res.string.settings_torrent_protocol
    "TORRENT_ENCRYPTION" -> Res.string.settings_torrent_encryption
    else -> null
}

@Composable
private fun ListPage(work: ImportWork, plan: FfiImportPlan, modifier: Modifier) {
    var choosing by remember { mutableStateOf(false) }
    val open = !work.busy && work.progress == null
    val able = plan.items.count { it.able }
    val ticked = plan.items.count { it.ticked }
    LazyColumn(modifier, contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        if (plan.folderUnusable) item { NoticeCard(stringResource(Res.string.import_bad_folder), null) }
        if (plan.privateTrackers) item { NoticeCard(stringResource(Res.string.import_private_trackers), null, failed = false) }
        if (plan.items.isEmpty() && plan.settings.isEmpty()) item { Text(stringResource(Res.string.import_nothing), Modifier.padding(8.dp)) }
        if (plan.items.isNotEmpty()) item {
            Column(Modifier.padding(horizontal = 8.dp)) {
                Text(stringResource(Res.string.import_selected, ticked, plan.items.size), style = MaterialTheme.typography.titleSmall)
                if (plan.items.any { it.torrent }) Note(stringResource(Res.string.import_checked_later))
                if (able > 0) TextButton(onClick = { work.tickAll(ticked < able) }, enabled = open) {
                    Text(stringResource(if (ticked < able) Res.string.import_select_all else Res.string.import_select_none))
                }
            }
        }
        items(plan.items, key = { it.key }, contentType = { "item" }) { ItemRow(work, it, open) }
        if (work.torrents != null) item {
            OutlinedButton(onClick = { choosing = true }, Modifier.padding(8.dp), enabled = open) { Text(stringResource(Res.string.import_other_folder)) }
        }
        if (plan.cookies > 0u) item {
            CheckRow(stringResource(Res.string.import_cookies), stringResource(Res.string.import_cookies_desc), plan.withCookies, open) { work.tickCookies(it) }
        }
        settings(work, plan.settings, open)
        cant(plan.unsupported)
    }
    if (choosing) FolderChooser(work) { choosing = false }
}

private fun LazyListScope.settings(work: ImportWork, settings: List<FfiImportSetting>, open: Boolean) {
    if (settings.isEmpty()) return
    item { Heading(stringResource(Res.string.import_settings)) }
    items(settings, key = { "setting ${it.key}" }) { s ->
        settingName(s.key)?.let { name ->
            CheckRow(stringResource(name), stringResource(Res.string.import_setting_change, s.now, s.next), s.on, open) { work.tickSetting(s.key, it) }
        }
    }
}

private fun LazyListScope.cant(unsupported: List<String>) {
    if (unsupported.isEmpty()) return
    item {
        Heading(stringResource(Res.string.import_cant))
        Note(unsupported.joinToString(" · "))
    }
}

@Composable
private fun CheckRow(title: String, text: String, on: Boolean, enabled: Boolean, failed: Boolean = false, onChange: (Boolean) -> Unit) = Row(
    Modifier.fillMaxWidth().heightIn(min = 56.dp).toggleable(value = on, enabled = enabled, role = Role.Checkbox, onValueChange = onChange).padding(vertical = 4.dp),
    verticalAlignment = Alignment.CenterVertically,
) {
    Checkbox(checked = on, onCheckedChange = null, enabled = enabled, modifier = Modifier.padding(horizontal = 12.dp))
    Column(Modifier.weight(1f)) {
        Text(title, style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
        if (text.isNotEmpty()) Text(text, style = MaterialTheme.typography.bodySmall, color = if (failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun ItemRow(work: ImportWork, item: FfiImportItem, open: Boolean) {
    var unfolded by rememberSaveable(item.key) { mutableStateOf(false) }
    val about = listOfNotNull(if (item.size >= 0) Format.bytes(item.size) else null, item.outcome).joinToString(" · ")
    Column {
        CheckRow(item.name, about, item.ticked, open && item.able, failed = item.problem) { work.tick(item.key, it) }
        if (!item.able || item.absent.isEmpty()) return@Column
        Column(Modifier.padding(start = 48.dp)) {
            Text(
                stringResource(Res.string.import_absent),
                Modifier.clickable { unfolded = !unfolded }.padding(vertical = 8.dp),
                style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary,
            )
            if (unfolded) {
                Note(item.absent.joinToString("\n"))
                CheckRow(stringResource(Res.string.import_absent_skip), "", item.skipsAbsent, open) { work.leaveOutMissing(item.key, it) }
            }
        }
    }
}

@Composable
private fun DonePage(work: ImportWork, result: FfiImportResult, modifier: Modifier) {
    LazyColumn(modifier, contentPadding = PaddingValues(horizontal = 24.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                counts(result.torrents.toInt(), result.downloads.toInt(), result.settings.toInt()).forEach { Text(it, style = MaterialTheme.typography.titleMedium) }
                if (result.unfinished.isNotEmpty()) Note(stringResource(Res.string.import_done_text))
            }
        }
        if (work.flud) item { NoticeCard(stringResource(Res.string.import_flud_cant), stringResource(Res.string.import_flud_cant_text), failed = false) }
        if (result.leftOut.isNotEmpty()) item { Heading(stringResource(Res.string.import_left_out)) }
        items(result.leftOut) { left ->
            Column {
                Text(left.name.ifEmpty { stringResource(Res.string.import_left_private) }, style = MaterialTheme.typography.bodyLarge, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Note(left.why)
            }
        }
        item { UndoButton(work) }
    }
}
