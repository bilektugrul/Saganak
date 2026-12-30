package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.SendToMobile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.CheckBox
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.SendState
import dev.saganak.core.doneOf
import dev.saganak.core.entryIdOf
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiSentFile
import dev.saganak.core.sendReason
import dev.saganak.core.sendState
import dev.saganak.data.DownloadItem
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

/** Files sent to a device, among the downloads; [now] is how they go. */
@Composable
fun SendRow(
    vm: MainViewModel,
    item: DownloadItem,
    sent: FfiSent,
    now: FfiSending?,
    selected: Boolean,
    onOpenDetail: () -> Unit,
    onClick: () -> Unit,
    onSelect: () -> Unit,
    onRemove: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = sent.sendState(now)
    val size = Format.bytes(item.totalBytes)
    val reason = sent.sendReason(state)
    DownloadRow(
        item = item.copy(fileName = offerTitle(sent.title, sent.offer?.files?.toInt() ?: 1)),
        live = null,
        selected = selected,
        onClick = onClick,
        onLongClick = onSelect,
        onPrimaryAction = { if (state.canPause) vm.pause(listOf(item.id)) else vm.resume(listOf(item.id)) },
        modifier = modifier,
        look = RowLook(
            icon = Icons.AutoMirrored.Outlined.SendToMobile,
            state = "${stringResource(state.text)} · ${sent.device}",
            about = when {
                state == SendState.RUNNING -> "${Format.bytes(item.downloadedBytes)} / $size · ${speedText(now?.speed?.toLong() ?: 0)}"
                reason != null -> stringResource(reason)
                state.hasProgress -> "${Format.bytes(item.downloadedBytes)} / $size"
                else -> size
            },
            action = if (state.canPause) Icons.Default.Pause else if (state == SendState.PAUSED) Icons.Default.PlayArrow else null,
            progress = state.hasProgress,
            failed = state == SendState.FAILED || state == SendState.NOT_SAVED,
        ),
        menu = { close -> SendMenu(vm, sent, state, onOpenDetail, onSelect, onRemove, close) },
    )
}

@Composable
private fun ColumnScope.SendMenu(
    vm: MainViewModel, sent: FfiSent, state: SendState,
    onOpenDetail: () -> Unit, onSelect: () -> Unit, onRemove: () -> Unit, close: () -> Unit,
) {
    @Composable
    fun entry(text: StringResource, icon: ImageVector, action: () -> Unit) = DropdownMenuItem(
        text = { Text(stringResource(text)) },
        leadingIcon = { Icon(icon, null) },
        onClick = { close(); action() },
    )
    val id = listOf(entryIdOf(sent.id))
    if (state.canPause) entry(Res.string.action_pause, Icons.Default.Pause) { vm.pause(id) }
    if (state == SendState.PAUSED) entry(Res.string.action_resume, Icons.Default.PlayArrow) { vm.resume(id) }
    // Files to pick again are picked in the details, which stay while the picker is open.
    if (state.canRepeat && sent.offer?.pick == false) entry(Res.string.sent_again, Icons.Default.Refresh) { vm.sendAgain(sent) }
    if (state.canStop) entry(Res.string.sent_stop, Icons.Default.Close) { vm.controller.stopSent(sent.id) }
    entry(Res.string.action_details, Icons.Outlined.Info, onOpenDetail)
    entry(Res.string.action_select, Icons.Outlined.CheckBox, onSelect)
    HorizontalDivider()
    entry(Res.string.action_remove_from_list, Icons.Default.Delete, onRemove)
}

/** How files sent to a device go, and each of them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SendDetailScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.controller.sent.collectAsStateWithLifecycle()
    val sending by vm.controller.sending.collectAsStateWithLifecycle()
    val sent = all.firstOrNull { it.id == id }
    val now = sending[id]
    val files by produceState(emptyList<FfiSentFile>(), sent, now) { value = vm.controller.sentFiles(id) }
    var menu by remember { mutableStateOf(false) }
    var confirmRemove by remember { mutableStateOf(false) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.detail_title)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                actions = {
                    if (sent != null) Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                        DropdownMenu(menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(Res.string.action_remove_from_list)) },
                                leadingIcon = { Icon(Icons.Default.Delete, null) },
                                onClick = { menu = false; confirmRemove = true },
                            )
                        }
                    }
                },
            )
        },
    ) { padding ->
        if (sent == null) {
            Text(stringResource(Res.string.detail_missing), Modifier.padding(padding).padding(24.dp))
            return@Scaffold
        }
        val state = sent.sendState(now)
        LazyColumn(Modifier.padding(padding).fillMaxSize().padding(horizontal = 16.dp)) {
            item { SendHead(sent, state) }
            if (state.hasProgress) item { SendProgress(sent, now) }
            item { SendActions(vm, sent, state) }
            item { SendFacts(sent, state) }
            item {
                Text(
                    pluralStringResource(Res.plurals.files_count, files.size, files.size),
                    style = MaterialTheme.typography.titleSmall,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(top = 16.dp, bottom = 4.dp),
                )
            }
            items(files) { SendFileRow(it) }
            item { Spacer(Modifier.height(24.dp)) }
        }
    }
    if (confirmRemove) RemoveSentDialog(
        onConfirm = {
            confirmRemove = false
            vm.controller.removeSent(listOf(id))
            onBack()
        },
        onDismiss = { confirmRemove = false },
    )
}

@Composable
private fun SendHead(sent: FfiSent, state: SendState) {
    val colors = MaterialTheme.colorScheme
    Row(Modifier.padding(vertical = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Surface(shape = CircleShape, color = colors.primary, contentColor = colors.onPrimary, modifier = Modifier.size(42.dp)) {
            Box(contentAlignment = Alignment.Center) { Icon(Icons.AutoMirrored.Outlined.SendToMobile, null, Modifier.size(22.dp)) }
        }
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            SelectionContainer {
                Text(offerTitle(sent.title, sent.offer?.files?.toInt() ?: 1), style = MaterialTheme.typography.titleMedium)
            }
            Text("${stringResource(state.text)} · ${sent.device}", style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant)
            sent.sendReason(state)?.let {
                val failed = state == SendState.FAILED || state == SendState.NOT_SAVED
                Text(stringResource(it), style = MaterialTheme.typography.bodySmall, color = if (failed) colors.error else colors.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun SendProgress(sent: FfiSent, now: FfiSending?) {
    val done = sent.doneOf(now)
    val size = sent.offer?.size?.toLong() ?: 0
    val speed = now?.takeIf { it.connected }?.speed?.toLong() ?: 0
    Column(Modifier.padding(bottom = 12.dp)) {
        LinearProgressIndicator(
            progress = { if (size > 0) (done.toFloat() / size).coerceIn(0f, 1f) else 0f },
            modifier = Modifier.fillMaxWidth(),
            drawStopIndicator = {},
        )
        Row(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalArrangement = Arrangement.SpaceBetween) {
            val style = MaterialTheme.typography.bodySmall
            Text("${Format.bytes(done)} / ${Format.bytes(size)}", style = style)
            if (speed > 0) {
                Text(speedText(speed), style = style)
                Text(stringResource(Res.string.send_left, durationText((size - done) / speed)), style = style)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SendActions(vm: MainViewModel, sent: FfiSent, state: SendState) {
    val pick = LocalPlatformUi.current.rememberSendPicker { vm.askWhereTo(it, sent.deviceId) }
    val id = listOf(entryIdOf(sent.id))

    @Composable
    fun main(text: StringResource, icon: ImageVector, action: () -> Unit) = Button(onClick = action) {
        Icon(icon, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(text))
    }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        when {
            state.canPause -> main(Res.string.action_pause, Icons.Default.Pause) { vm.pause(id) }
            state == SendState.PAUSED -> main(Res.string.action_resume, Icons.Default.PlayArrow) { vm.resume(id) }
            state.canRepeat && sent.offer?.pick == true -> main(Res.string.sent_pick, Icons.Default.Refresh, pick)
            state.canRepeat -> main(Res.string.sent_again, Icons.Default.Refresh) { vm.sendAgain(sent) }
        }
        if (state.canStop) OutlinedButton(onClick = { vm.controller.stopSent(sent.id) }) {
            Icon(Icons.Default.Close, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.sent_stop))
        }
    }
}

@Composable
private fun SendFacts(sent: FfiSent, state: SendState) = Column(Modifier.padding(top = 12.dp)) {
    val platform = LocalPlatformUi.current
    InfoRow(stringResource(Res.string.send_device), stringResource(Res.string.send_device_local, sent.device), inset = 0.dp) { platform.copy(sent.device) }
    val added = formatDate(sent.createdAt)
    InfoRow(stringResource(Res.string.info_created), added, inset = 0.dp) { platform.copy(added) }
    if (state.canStop) Text(
        stringResource(Res.string.send_stay_on_wifi),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(top = 8.dp),
    )
}

@Composable
private fun SendFileRow(file: FfiSentFile) = Column(Modifier.fillMaxWidth().padding(vertical = 8.dp)) {
    Text(file.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    val size = file.size.toLong()
    if (file.state == "RUNNING" && size > 0) LinearProgressIndicator(
        progress = { (file.done.toFloat() / size).coerceIn(0f, 1f) },
        modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
        drawStopIndicator = {},
    )
    val state = when (file.state) {
        "RUNNING" -> Res.string.sent_sending
        "PAUSED" -> Res.string.send_state_paused_there
        "FAILED" -> Res.string.send_file_not_saved
        "DONE" -> Res.string.send_state_done
        "CANCELLED" -> Res.string.send_file_cancelled
        "LOST" -> Res.string.send_file_lost
        else -> Res.string.status_queued
    }
    val failed = file.state == "FAILED" || file.state == "LOST"
    Text(
        "${Format.bytes(size)} · ${stringResource(state)}",
        style = MaterialTheme.typography.bodySmall,
        color = if (failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** Asks before what was sent leaves the list, which ends it when it isn't over. */
@Composable
fun RemoveSentDialog(onConfirm: () -> Unit, onDismiss: () -> Unit) = AlertDialog(
    onDismissRequest = onDismiss,
    icon = { Icon(Icons.Default.Delete, null) },
    title = { Text(stringResource(Res.string.send_remove_title)) },
    text = { Text(stringResource(Res.string.send_remove_desc)) },
    confirmButton = { TextButton(onClick = onConfirm) { Text(stringResource(Res.string.action_remove_from_list)) } },
    dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
)

/** Says why files weren't sent again. */
@Composable
fun SendRefusals(vm: MainViewModel) {
    val platform = LocalPlatformUi.current
    LaunchedEffect(Unit) { vm.sendRefusals.collect { (device, why) -> platform.toast(refusedText(why, device)) } }
}

/** Why nothing is fetched by a device that accepted files. */
@Composable
fun NotReached(device: String, modifier: Modifier = Modifier) {
    Card(modifier.fillMaxWidth()) {
        Row(Modifier.padding(16.dp)) {
            Icon(Icons.Outlined.WarningAmber, null, tint = MaterialTheme.colorScheme.primary)
            Column(Modifier.padding(start = 12.dp)) {
                Text(stringResource(Res.string.device_not_reached, device), style = MaterialTheme.typography.titleSmall)
                Text(
                    stringResource(Res.string.device_not_reached_desc),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
