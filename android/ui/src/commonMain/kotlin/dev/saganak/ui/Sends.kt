package dev.saganak.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.SendToMobile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.CheckBox
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.SendState
import dev.saganak.core.doneOf
import dev.saganak.core.entryIdOf
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiSentFile
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.core.sendReason
import dev.saganak.core.sendState
import dev.saganak.data.DownloadItem
import dev.saganak.data.StorageKind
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

/** A file that was sent, as something that can be opened here; null for one that was only kept open for sending. */
fun openable(file: FfiSentFile): DownloadItem? {
    val document = file.place.startsWith("content://")
    if (!document && !file.place.startsWith("/")) return null
    return DownloadItem(
        url = "", fileName = file.name, fileRef = file.place, storageKind = if (document) StorageKind.SAF else StorageKind.PATH,
    )
}

/** How files sent to a device go, and each of them. */
@Composable
fun SendDetailScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.controller.sent.collectAsStateWithLifecycle()
    val sending by vm.controller.sending.collectAsStateWithLifecycle()
    val sent = all.firstOrNull { it.id == id } ?: return NoDetails(onBack)
    val now = sending[id]
    val state = sent.sendState(now)
    val files by produceState(emptyList<FfiSentFile>(), sent, now) { value = vm.controller.sentFiles(id) }
    val devices by vm.controller.devices.collectAsStateWithLifecycle()
    val platform = LocalPlatformUi.current
    val pick = platform.rememberSendPicker { vm.askWhereTo(it, sent.deviceId) }
    val speeds = rememberSpeeds(state == SendState.RUNNING) { vm.controller.sending.value[id]?.speed?.toLong() ?: 0L }
    val pager = rememberPagerState { SENT_TABS.size }
    var confirmRemove by remember { mutableStateOf(false) }
    val toOpen = files.firstNotNullOfOrNull(::openable)
    val title = offerTitle(sent.title, sent.offer?.files?.toInt() ?: 1)
    // Files shared into the app are closed when the offer ends, so they can't be sent again from here.
    val sendable = files.isNotEmpty() && files.none { it.place.startsWith("held:") }
    val actions = sendActions(
        state, pick = sent.offer?.pick == true, opens = toOpen != null, others = sendable && devices.any { it.id != sent.deviceId },
    )

    fun act(action: DetailAction) {
        val entry = listOf(entryIdOf(id))
        when (action) {
            DetailAction.PAUSE -> vm.pause(entry)
            DetailAction.RESUME -> vm.resume(entry)
            DetailAction.SEND_AGAIN -> vm.sendAgain(sent)
            DetailAction.PICK_AGAIN -> pick()
            DetailAction.STOP_SENDING -> vm.controller.stopSent(id)
            DetailAction.OPEN -> toOpen?.let(platform::open)
            DetailAction.SEND_ELSEWHERE -> vm.askWhereTo(
                FilesToSend(files.map { FileToSend(it.name, it.size.toLong()) }) { device ->
                    vm.controller.sendFiles(device, files.map { FfiShareFile(it.place, it.name, it.size) })
                },
            )
            else -> Unit
        }
    }

    DetailPage(
        SENT_TABS, pager, title,
        topBar = {
            DetailTopBar(
                onBack, onShare = null, onDelete = { confirmRemove = true }, menu = actions.menu,
                deleteLabel = Res.string.action_remove_from_list, onAction = ::act,
            )
        },
        progress = { sendProgress(sent, state, now, files, speeds) },
    ) { tab, side ->
        if (tab == DetailTab.INFO) SendInfoPage(sent, side)
        else StatusColumn(side) {
            val failed = state.failed
            DetailHead(Icons.AutoMirrored.Outlined.SendToMobile, title, "${stringResource(state.text)} · ${sent.device}", failed)
            ProgressCard(sendProgress(sent, state, now, files, speeds))
            sent.sendReason(state)?.let { NoticeCard(stringResource(state.text), stringResource(it), failed) }
            ActionTiles(actions.tiles, onAction = ::act)
            if (state.canStop) Text(
                stringResource(Res.string.send_stay_on_wifi),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (files.isNotEmpty()) DetailCard {
                CardTitle(stringResource(Res.string.torrent_tab_files), pluralStringResource(Res.plurals.files_count, files.size, files.size))
                files.forEachIndexed { i, file ->
                    if (i > 0) RowDivider()
                    SendFileRow(file)
                }
            }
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

private val SendState.failed: Boolean get() = this == SendState.FAILED || this == SendState.NOT_SAVED

@Composable
private fun sendProgress(sent: FfiSent, state: SendState, now: FfiSending?, files: List<FfiSentFile>, speeds: List<Long>): Progress {
    val size = sent.offer?.size?.toLong() ?: 0L
    val done = if (state == SendState.DONE) size else sent.doneOf(now)
    val fraction = if (size > 0) (done.toFloat() / size).coerceIn(0f, 1f) else if (state == SendState.DONE) 1f else 0f
    val running = state == SendState.RUNNING
    val speed = now?.takeIf { it.connected }?.speed?.toLong() ?: 0L
    val arrived = stringResource(Res.string.torrent_tab_files) to "${files.count { it.state == "DONE" }} / ${files.size}"
    return Progress(
        stringResource(Res.string.percent, (fraction * 100).toInt()),
        if (state == SendState.DONE) Format.bytes(size) else "${Format.bytes(done)} / ${Format.bytes(size)}",
        fraction, fillTo(fraction),
        if (!state.hasProgress) listOf(arrived)
        else listOf(
            stringResource(Res.string.detail_speed) to if (running) speedText(speed) else "—",
            stringResource(Res.string.detail_eta) to if (speed > 0) durationText((size - done) / speed) else "—",
            arrived,
        ),
        speed = if (running) speedText(speed) else null, history = speeds.takeIf { running }, failed = state.failed,
    )
}

@Composable
private fun SendInfoPage(sent: FfiSent, side: Dp) = TabColumn(side) {
    val platform = LocalPlatformUi.current

    @Composable
    fun row(label: StringResource, value: String, copied: String = value) =
        InfoRow(stringResource(label), value, inset = 0.dp) { platform.copy(copied) }
    DetailCard {
        CardTitle(stringResource(Res.string.torrent_tab_info))
        row(Res.string.send_device, stringResource(Res.string.send_device_local, sent.device), sent.device)
        sent.offer?.let { row(Res.string.info_size, Format.bytes(it.size.toLong())) }
        row(Res.string.info_created, formatDate(sent.createdAt))
    }
}

@Composable
private fun SendFileRow(file: FfiSentFile) {
    val colors = MaterialTheme.colorScheme
    val size = file.size.toLong()
    val fraction = if (file.state == "DONE" || size <= 0) 1f else (file.done.toFloat() / size).coerceIn(0f, 1f)
    val state = when (file.state) {
        "RUNNING" -> Res.string.sent_sending
        "PAUSED" -> Res.string.send_state_paused_there
        "FAILED" -> Res.string.send_file_not_saved
        "DONE" -> Res.string.send_state_done
        "CANCELLED" -> Res.string.send_file_cancelled
        "LOST" -> Res.string.send_file_lost
        else -> Res.string.status_queued
    }
    val over = file.state == "FAILED" || file.state == "LOST" || file.state == "CANCELLED"
    PartRow(
        file.name, if (over) "" else stringResource(Res.string.percent, (fraction * 100).toInt()), fraction = if (over) null else fraction,
        left = stringResource(state),
        right = if (file.state == "RUNNING") "${Format.bytes(file.done.toLong())} / ${Format.bytes(size)}" else Format.bytes(size),
        leftColor = if (over && file.state != "CANCELLED") colors.error else colors.onSurfaceVariant,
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
