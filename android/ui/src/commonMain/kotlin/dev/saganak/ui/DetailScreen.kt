package dev.saganak.ui

import androidx.compose.foundation.Image
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.runtime.produceState
import dev.saganak.engine.FileNames
import dev.saganak.engine.FileCategory
import dev.saganak.core.str
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Layers
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.foundation.shape.RoundedCornerShape
import dev.saganak.core.MergeProgress
import dev.saganak.core.LiveStats
import dev.saganak.core.MergeStage
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.clickable
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.CheckCircle
import kotlinx.coroutines.delay
import androidx.compose.ui.draw.rotate
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import dev.saganak.core.DeleteMode
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.combinedClickable
import androidx.compose.animation.animateContentSize
import dev.saganak.core.RefreshResult
import dev.saganak.core.sentIdOf
import androidx.compose.material.icons.outlined.InstallMobile
import dev.saganak.core.ThreadState
import dev.saganak.core.StreamConnection
import dev.saganak.core.FileSource
import dev.saganak.core.ThreadStats
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.Format
import dev.saganak.engine.Hls
import dev.saganak.engine.Dash
import androidx.compose.material.icons.automirrored.filled.List
import dev.saganak.engine.ResumeSupport
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun DetailScreen(
    vm: MainViewModel, id: Long, onOpenLog: () -> Unit, onVerify: () -> Unit, onOpenStream: () -> Unit, onOpenSources: () -> Unit,
    onOpenRules: (String) -> Unit, onBack: () -> Unit,
) {
    sentIdOf(id)?.let {
        SendDetailScreen(vm, it, onBack)
        return
    }
    val all by vm.all.collectAsStateWithLifecycle()
    val liveMap by vm.live.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    val platform = LocalPlatformUi.current
    var confirmDelete by remember { mutableStateOf(false) }
    val sendTo = rememberDeviceSender(vm.controller) {}
    val sendLabel = sendLabel(vm.controller)
    var refresh by remember { mutableStateOf(false) }
    var checksum by remember { mutableStateOf(false) }
    var limit by remember { mutableStateOf(false) }
    var editMirrors by remember { mutableStateOf(false) }
    var confirmRestart by remember { mutableStateOf(false) }
    var diagnosing by remember { mutableStateOf(false) }
    val missingIds by vm.missing.collectAsStateWithLifecycle()
    val missing = item != null && item.status == DownloadStatus.COMPLETED && item.id in missingIds
    val pickFile = platform.rememberFilePicker { ref, saf -> vm.relocate(id, ref, saf) }
    LaunchedEffect(id) { vm.checkMissing() }

    if (item?.isTorrent == true) {
        TorrentDetailScreen(vm, item, missing, pickFile, onOpenLog, onOpenRules, onBack)
        return
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.detail_title)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                actions = {
                    if (item != null) {
                        if (sendLabel != null && item.isOneFile && !missing) IconButton(onClick = { vm.askWhereTo(listOf(item)) }) {
                            Icon(Icons.Outlined.Devices, stringResource(Res.string.device_send_file))
                        } else if (sendLabel != null && item.fromDevice == null) IconButton(onClick = { sendTo { device -> vm.controller.sendDownloads(device, listOf(id)) } }) {
                            Icon(Icons.Outlined.Devices, sendLabel)
                        }
                        if (item.fromDevice == null || item.isOneFile) IconButton(onClick = { platform.share(item) }) { Icon(Icons.Default.Share, stringResource(Res.string.action_share)) }
                        IconButton(onClick = { confirmDelete = true }) { Icon(Icons.Default.Delete, stringResource(Res.string.action_delete)) }
                    }
                },
            )
        },
    ) { padding ->
        if (item == null) {
            Text(stringResource(Res.string.detail_missing), Modifier.padding(padding).padding(24.dp))
            return@Scaffold
        }
        val live = liveMap[item.id]
        val verifiedIds by vm.verified.collectAsStateWithLifecycle()
        val verified = item.id in verifiedIds || item.options.cookies?.contains("cf_clearance=") == true
        val downloaded = downloadedOf(item, live)
        val total = totalOf(item, live)
        Column(
            Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(if (item.fromDevice != null) Icons.Outlined.InstallMobile else categoryIcon(item.category), null, Modifier.size(36.dp), tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    SelectionContainer { Text(item.fileName, style = MaterialTheme.typography.titleMedium) }
                    Text(
                        if (missing) stringResource(Res.string.file_missing)
                        else if (item.status == DownloadStatus.FAILED || item.errorKind != null && !item.waitsForDevice) failureLabel(item)
                        else receivedLabel(item, senderName(vm.controller, item)),
                        style = MaterialTheme.typography.bodyMedium,
                        color = if (item.errorKind != null && !item.waitsForDevice || missing) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }

            if (!missing && item.status == DownloadStatus.COMPLETED && FileNames.categoryOf(item.fileName, item.mimeType) == FileCategory.IMAGE) {
                val platform = LocalPlatformUi.current
                val preview by produceState<ImageBitmap?>(null, item.id, item.fileRef) {
                    value = platform.previewImage(item, 1600)
                }
                preview?.let {
                    Card {
                        Image(
                            it,
                            contentDescription = item.fileName,
                            contentScale = ContentScale.Fit,
                            modifier = Modifier.fillMaxWidth().heightIn(max = 360.dp).padding(8.dp),
                        )
                    }
                }
            }
            if (missing) MissingCard(pickFile, onRestart = if (item.givenOnce) null else ({ confirmRestart = true }), onRemove = { confirmDelete = true })

            // Progress and segment map
            val merge = live?.merge
            if (merge != null) MergeCard(merge) else Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
                Column(Modifier.padding(16.dp)) {
                    Row(verticalAlignment = Alignment.Bottom) {
                        Text(
                            if (total > 0) stringResource(Res.string.percent, downloaded * 100 / total) else Format.bytes(downloaded),
                            style = MaterialTheme.typography.displaySmall,
                            color = MaterialTheme.colorScheme.primary,
                        )
                        Spacer(Modifier.weight(1f))
                        Text(
                            if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else stringResource(Res.string.size_unknown),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                    Spacer(Modifier.height(12.dp))
                    SegmentMap(live?.segments ?: item.segmentStates, total, Modifier.fillMaxWidth().height(14.dp), done = item.status == DownloadStatus.COMPLETED)
                    if (live != null) {
                        Spacer(Modifier.height(12.dp))
                        Row {
                            Stat(stringResource(Res.string.detail_speed), speedText(live.speed), Modifier.weight(1f))
                            if (!live.recording) Stat(stringResource(Res.string.detail_average_speed), if (live.average > 0) speedText(live.average) else "—", Modifier.weight(1f))
                            if (live.recording) Stat(stringResource(Res.string.live_recorded), Format.clock(live.recordingMs), Modifier.weight(1f))
                            else Stat(stringResource(Res.string.detail_eta), if (live.eta >= 0) durationText(live.eta) else "—", Modifier.weight(1f))
                            Stat(stringResource(Res.string.detail_connections), live.connections.toString(), Modifier.weight(1f))
                        }
                        Spacer(Modifier.height(8.dp))
                        SpeedGraph(live.history, Modifier.fillMaxWidth().height(80.dp))
                    }
                }
            }

            // Actions
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                when {
                    missing -> Unit
                    item.status == DownloadStatus.COMPLETED -> Button(onClick = { platform.open(item) }) {
                        Icon(Icons.Outlined.FolderOpen, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_open))
                    }
                    live?.recording == true -> Button(onClick = { vm.pause(listOf(item.id)) }) {
                        Icon(Icons.Default.Stop, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.live_stop))
                    }
                    item.status.canPause -> Button(onClick = { vm.pause(listOf(item.id)) }) {
                        Icon(Icons.Default.Pause, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_pause))
                    }
                    else -> Button(onClick = { vm.resume(listOf(item.id)) }) {
                        Icon(Icons.Default.PlayArrow, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_resume))
                    }
                }
                if (item.mimeType == Hls.MIME || item.mimeType == Dash.MIME) {
                    if (item.status == DownloadStatus.REVIEW) Button(onClick = onOpenStream) {
                        Icon(Icons.AutoMirrored.Filled.List, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.stream_open))
                    } else FilledTonalButton(onClick = onOpenStream) {
                        Icon(Icons.AutoMirrored.Filled.List, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.stream_open))
                    }
                    FilledTonalButton(onClick = onOpenSources) {
                        Icon(Icons.Outlined.Dns, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.stream_sources))
                    }
                }
                if (!missing && !item.givenOnce) FilledTonalButton(onClick = { confirmRestart = true }) {
                    Icon(Icons.Default.Refresh, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_restart))
                }
                if (item.status == DownloadStatus.FAILED && item.fromDevice == null) {
                    FilledTonalButton(onClick = { diagnosing = true }) {
                        Icon(Icons.Default.Search, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.diag_check))
                    }
                }
                if (item.status != DownloadStatus.COMPLETED) {
                    if (item.fromDevice == null) FilledTonalButton(onClick = { refresh = true }) {
                        Icon(Icons.Default.Link, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_refresh_link))
                    }
                    FilledTonalButton(onClick = { limit = true }) {
                        Icon(Icons.Outlined.Speed, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_limits))
                    }
                    if (item.fromDevice == null && item.mimeType != Hls.MIME && item.mimeType != Dash.MIME) FilledTonalButton(onClick = { editMirrors = true }) {
                        Icon(Icons.Outlined.Dns, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_mirrors))
                    }
                } else {
                    FilledTonalButton(onClick = { checksum = true }) {
                        Icon(Icons.Outlined.VerifiedUser, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_verify))
                    }
                }
            }

            if (item.status != DownloadStatus.COMPLETED) {
                val threads = live?.threads?.takeIf { it.isNotEmpty() }
                    ?: item.segmentStates.sortedBy { it.start }.map {
                        ThreadStats(it, 0, if (it.done) ThreadState.DONE else ThreadState.IDLE)
                    }
                val streamLive = live?.takeIf { it.merge == null && item.isStream() }
                if (streamLive != null && threads.isNotEmpty() && streamLive.streamConnections.isNotEmpty()) StreamPartsTable(threads, streamLive.streamConnections, streamLive.trackParts)
                else if (threads.isNotEmpty()) PartsTable(
                    threads,
                    connections = if (item.singleReason() != null || live?.rangeThrottled == true && live.severalSources.isEmpty()) 1 else item.connections,
                    running = live != null, serverLimit = live?.serverLimit ?: 0, rangeThrottled = live?.rangeThrottled == true,
                    sources = live?.sources.orEmpty(), several = live?.severalSources.orEmpty(),
                )
            }

            HoldCard(vm, item, onOpenRules)
            ErrorCard(item, verified, onVerify)

            FileFigures(item, live, senderName(vm.controller, item))
            LogCard(vm, item.id, onOpenLog)
        }

        if (confirmDelete) {
            DeleteDialog(1, onConfirm = { mode ->
                vm.delete(listOf(item.id), mode)
                confirmDelete = false
                if (mode != DeleteMode.FILES) onBack()
            }, onDismiss = { confirmDelete = false })
        }
        if (diagnosing) DiagnoseDialog(vm, item) { diagnosing = false }
    if (confirmRestart) {
            RestartDialog(1, downloaded, onConfirm = { vm.restart(listOf(item.id)); confirmRestart = false }, onDismiss = { confirmRestart = false })
        }
        if (refresh) RefreshLinkDialog(vm, item) { refresh = false }
        if (checksum) ChecksumDialog(vm, item) { checksum = false }
        if (limit) LimitsDialog(vm, item) { limit = false }
        if (editMirrors) MirrorsDialog(vm, item) { editMirrors = false }
    }
}

/** The figures of a download as a table, with what is too long for it in rows of their own. */
@Composable
private fun FileFigures(item: DownloadItem, live: LiveStats?, sender: String?) {
    val platform = LocalPlatformUi.current

    @Composable
    fun row(label: String, value: String, mono: Boolean = false) = InfoRow(label, value, mono, inset = 0.dp) { platform.copy(value) }
    Column {
        FigureTitle(stringResource(Res.string.figure_transfer))
        FigureTable(fileTransfer(item, live))
        FigureTitle(stringResource(Res.string.figure_information))
        FigureTable(fileInfo(item))
        row(stringResource(Res.string.figure_name), item.fileName)
        row(stringResource(Res.string.info_location), platform.describeLocation(item.storageKind, item.dirRef) + (item.subDir?.let { "/$it" } ?: ""))
        ownRuleText(item)?.let { row(stringResource(Res.string.info_network_rule), it) }
        if (sender != null) row(stringResource(Res.string.detail_sent_by), sender)
        else row(stringResource(Res.string.info_url), item.url, mono = true)
        item.finalUrl?.takeIf { it != item.url && sender == null }?.let { row(stringResource(Res.string.info_final_url), it, mono = true) }
        if (item.mirrors.isNotEmpty()) row(stringResource(Res.string.info_mirrors), item.mirrors.joinToString("\n"), mono = true)
        item.singleReason()?.let { row(stringResource(Res.string.figure_multi), singleReasonText(it)) }
        item.etag?.let { row("ETag", it, mono = true) }
        item.checksumActual?.let { row(item.checksumType?.algorithm ?: "Hash", it, mono = true) }
        item.checksumVerified?.let {
            row(stringResource(Res.string.info_checksum), stringResource(if (it) Res.string.checksum_ok else Res.string.checksum_bad))
        }
    }
}

@Composable
private fun fileTransfer(item: DownloadItem, live: LiveStats?): List<Figure> = listOf(
    Figure(stringResource(Res.string.figure_active), activeOf(item, live).let { if (it >= 1000) durationText(it / 1000) else "—" }),
    if (live?.recording == true) Figure(stringResource(Res.string.live_recorded), Format.clock(live.recordingMs))
    else Figure(stringResource(Res.string.detail_eta), live?.eta?.takeIf { it >= 0 }?.let { durationText(it) } ?: "—"),
    Figure(
        stringResource(Res.string.detail_speed), live?.let { speedText(it.speed) } ?: "—",
        live?.average?.takeIf { it > 0 }?.let { stringResource(Res.string.figure_average, speedText(it)) },
    ),
    Figure(stringResource(Res.string.info_speed_limit), if (item.speedLimit > 0) speedText(item.speedLimit) else stringResource(Res.string.unlimited)),
    Figure(
        stringResource(Res.string.detail_connections), item.connections.toString(),
        live?.let { stringResource(Res.string.figure_working, it.connections) },
    ),
    Figure(
        stringResource(Res.string.info_resume),
        when (item.resumeSupport) {
            ResumeSupport.SUPPORTED -> stringResource(Res.string.figure_yes)
            ResumeSupport.NOT_SUPPORTED -> stringResource(Res.string.figure_no)
            ResumeSupport.UNKNOWN -> "—"
        },
    ),
)

@Composable
private fun fileInfo(item: DownloadItem): List<Figure> = listOf(
    Figure(
        stringResource(Res.string.info_size), if (item.totalBytes >= 0) Format.bytes(item.totalBytes) else "—",
        item.totalBytes.takeIf { it >= 1024 }?.let { "$it B" },
    ),
    Figure(stringResource(Res.string.info_type), item.mimeType ?: "—"),
    Figure(stringResource(Res.string.info_created), formatDate(item.createdAt)),
    Figure(stringResource(Res.string.info_finished), if (item.finishedAt > 0) formatDate(item.finishedAt) else "—"),
    Figure(
        stringResource(Res.string.figure_multi),
        when {
            !item.probed -> "—"
            item.singleReason() == null -> stringResource(Res.string.multi_supported)
            else -> stringResource(Res.string.figure_no)
        },
    ),
    Figure(stringResource(Res.string.figure_server_date), item.lastModified?.let(::serverDate) ?: "—"),
)

/** The server's own way of writing a date, in the user's. */
private fun serverDate(text: String): String = runCatching {
    SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss zzz", Locale.US).parse(text)?.let { formatDate(it.time) }
}.getOrNull() ?: text

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun MissingCard(onFind: () -> Unit, onRestart: (() -> Unit)?, onRemove: () -> Unit) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.WarningAmber, null)
                Spacer(Modifier.width(8.dp))
                Text(stringResource(Res.string.file_missing_title), style = MaterialTheme.typography.titleSmall)
            }
            Text(stringResource(Res.string.file_missing_desc), style = MaterialTheme.typography.bodyMedium)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = onFind) {
                    Icon(Icons.Default.Search, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_find_file))
                }
                if (onRestart != null) FilledTonalButton(onClick = onRestart) {
                    Icon(Icons.Default.Refresh, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_download_again))
                }
                FilledTonalButton(onClick = onRemove) {
                    Icon(Icons.Default.Delete, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.action_remove_from_list))
                }
            }
        }
    }
}

@Composable
private fun MirrorsDialog(vm: MainViewModel, item: DownloadItem, onDismiss: () -> Unit) {
    var text by remember { mutableStateOf(item.mirrors.joinToString("\n")) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.action_mirrors)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(Res.string.mirrors_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                OutlinedTextField(
                    text, { text = it }, label = { Text(stringResource(Res.string.add_mirrors)) },
                    placeholder = { Text("https://mirror.example/file.iso") },
                    minLines = 3, maxLines = 8, modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = { vm.setMirrors(item.id, vm.parseMirrors(item.url, text)); onDismiss() }) { Text(stringResource(Res.string.action_apply)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

internal fun formatDate(ms: Long): String = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(ms))

/** Merging a finished stream: the steps, the current step's progress, speed and times. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun MergeCard(m: MergeProgress) {
    val colors = MaterialTheme.colorScheme
    val fraction = if (m.total > 0) (m.done.toFloat() / m.total).coerceIn(0f, 1f) else 0f
    val progress by animateFloatAsState(fraction)
    val steps = m.stages.map { stage ->
        stage to stringResource(
            when (stage) {
                MergeStage.JOINING -> Res.string.merge_step_join
                MergeStage.SUBTITLES -> Res.string.merge_step_subtitles
                MergeStage.MUXING -> if (m.subtitles > 0) Res.string.merge_step_mux_subtitles else Res.string.merge_step_mux
                MergeStage.FINALIZING -> Res.string.merge_step_finalize
                MergeStage.SAVING -> Res.string.merge_step_save
            },
        )
    }
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Layers, null, tint = colors.primary)
                Spacer(Modifier.width(10.dp))
                Column(Modifier.weight(1f)) {
                    Text(stringResource(Res.string.merge_title), style = MaterialTheme.typography.titleMedium)
                    Text(
                        stringResource(Res.string.merge_step_of, m.step, m.stages.size, steps.getOrNull(m.step - 1)?.second.orEmpty()),
                        style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant,
                    )
                }
            }
            Row(verticalAlignment = Alignment.Bottom) {
                Text(if (m.total > 0) stringResource(Res.string.percent, (fraction * 100).toInt()) else "…", style = MaterialTheme.typography.displaySmall, color = colors.primary)
                Spacer(Modifier.weight(1f))
                Text(
                    when {
                        m.total <= 0 -> ""
                        m.stage == MergeStage.MUXING -> "${mediaClock(m.done / 1000)} / ${mediaClock(m.total / 1000)}"
                        else -> "${Format.bytes(m.done)} / ${Format.bytes(m.total)}"
                    },
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            LinearProgressIndicator(
                progress = { progress },
                modifier = Modifier.fillMaxWidth().height(8.dp).clip(RoundedCornerShape(4.dp)),
                trackColor = colors.surfaceContainerHighest,
                drawStopIndicator = {},
                gapSize = 0.dp,
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                steps.forEachIndexed { i, (_, label) ->
                    val state = when {
                        i + 1 < m.step -> 2
                        i + 1 == m.step -> 1
                        else -> 0
                    }
                    Row(
                        Modifier.clip(RoundedCornerShape(50))
                            .background(if (state == 1) colors.primaryContainer else colors.surfaceContainerHighest)
                            .padding(horizontal = 10.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (state == 2) Icon(Icons.Default.CheckCircle, null, Modifier.size(16.dp), tint = colors.primary)
                        else Text("${i + 1}", style = MaterialTheme.typography.labelMedium, color = if (state == 1) colors.onPrimaryContainer else colors.onSurfaceVariant)
                        Spacer(Modifier.width(6.dp))
                        Text(
                            label, style = MaterialTheme.typography.labelMedium,
                            color = if (state == 1) colors.onPrimaryContainer else colors.onSurfaceVariant,
                        )
                    }
                }
            }
            Row {
                Stat(stringResource(if (m.stage == MergeStage.JOINING) Res.string.detail_speed else Res.string.merge_output_speed), speedText(m.speed), Modifier.weight(1f))
                Stat(stringResource(Res.string.detail_eta), if (m.eta >= 0) durationText(m.eta) else "—", Modifier.weight(1f))
                Stat(stringResource(Res.string.merge_elapsed), durationText(m.elapsedMs / 1000), Modifier.weight(1f))
            }
            if (m.stage == MergeStage.MUXING) {
                Text(
                    listOfNotNull(
                        if (m.factor > 0) stringResource(Res.string.merge_factor, "%.1f".format(m.factor)) else null,
                        if (m.outputBytes > 0) stringResource(Res.string.merge_output, Format.bytes(m.outputBytes)) else null,
                        stringResource(Res.string.merge_tracks, m.audioTracks),
                        if (m.subtitles > 0) stringResource(Res.string.merge_subtitles, m.subtitles) else null,
                    ).joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant,
                )
            }
        }
    }
}

private fun mediaClock(seconds: Long): String {
    val h = seconds / 3600
    val m = seconds % 3600 / 60
    val s = seconds % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}

@Composable
internal fun Stat(label: String, value: String, modifier: Modifier) {
    Column(modifier) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.titleSmall)
    }
}

@Composable
internal fun FigureLabel(text: String) = Text(text, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.Bold)

/** Long values (signed links etc.) are shortened to two lines; "Show all" expands and collapses them. */
@Composable
internal fun InfoRow(
    label: String, value: String, mono: Boolean = false, strong: Boolean = false, inset: Dp = 16.dp, onLongClick: (() -> Unit)? = null,
) {
    var expanded by remember(value) { mutableStateOf(false) }
    var overflows by remember(value) { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val rowModifier = if (onLongClick == null) Modifier else Modifier.onSecondaryClick(onLongClick).combinedClickable(
        onClick = {},
        onLongClick = { haptics.performHapticFeedback(HapticFeedbackType.LongPress); onLongClick() },
    )
    Column(
        rowModifier.fillMaxWidth().padding(horizontal = inset, vertical = if (strong) 14.dp else 6.dp),
        verticalArrangement = Arrangement.spacedBy(if (strong) 4.dp else 0.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (strong) FigureLabel(label)
            else Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (onLongClick != null) {
                Text(
                    " · " + stringResource(Res.string.hold_to_copy),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                )
            }
        }
        val text = @Composable {
            Text(
                value,
                style = if (mono) MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace) else MaterialTheme.typography.bodyMedium,
                maxLines = if (expanded) Int.MAX_VALUE else COLLAPSED_LINES,
                overflow = TextOverflow.Ellipsis,
                onTextLayout = { if (!expanded) overflows = it.hasVisualOverflow },
            )
        }
        if (onLongClick == null) SelectionContainer { text() } else text()
        if (overflows || expanded) {
            Text(
                stringResource(if (expanded) Res.string.action_collapse else Res.string.action_show_all),
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
                modifier = Modifier.clip(MaterialTheme.shapes.small).clickable { expanded = !expanded }.padding(vertical = 4.dp),
            )
        }
    }
    HorizontalDivider(Modifier.padding(horizontal = inset), color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.4f))
}

private const val COLLAPSED_LINES = 2

@Composable
private fun RefreshLinkDialog(vm: MainViewModel, item: DownloadItem, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var url by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var mismatch by remember { mutableStateOf(false) }
    var confirming by remember { mutableStateOf(false) }
    val platform = LocalPlatformUi.current

    fun run(force: Boolean) {
        busy = true
        message = null
        confirming = false
        scope.launch {
            when (val r = vm.refreshLink(item.id, url.trim(), force)) {
                RefreshResult.Ok -> {
                    platform.toast(str(Res.string.refresh_done))
                    onDone()
                }
                is RefreshResult.SizeMismatch -> {
                    mismatch = true
                    message = str(Res.string.refresh_size_mismatch, Format.bytes(r.expected), Format.bytes(r.actual))
                }
                RefreshResult.FileChanged -> {
                    mismatch = true
                    message = str(Res.string.refresh_file_changed)
                }
                is RefreshResult.Error -> message = r.message
            }
            busy = false
        }
    }

    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(Res.string.action_refresh_link)) },
        text = {
            if (confirming) {
                Text(stringResource(Res.string.refresh_confirm), style = MaterialTheme.typography.bodyMedium)
                return@AlertDialog
            }
            Column {
                Text(stringResource(Res.string.refresh_desc), style = MaterialTheme.typography.bodyMedium)
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(url, { url = it; mismatch = false }, label = { Text(stringResource(Res.string.refresh_new_url)) }, maxLines = 4, modifier = Modifier.fillMaxWidth())
                if (busy) CircularProgressIndicator(Modifier.padding(top = 12.dp).size(24.dp))
                message?.let { Text(it, Modifier.padding(top = 12.dp), color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            when {
                confirming -> TextButton(onClick = { run(force = false) }) { Text(stringResource(Res.string.refresh_confirm_yes)) }
                mismatch -> TextButton(enabled = !busy, onClick = { run(force = true) }) { Text(stringResource(Res.string.refresh_restart_anyway)) }
                else -> TextButton(enabled = !busy && url.isNotBlank(), onClick = { confirming = true }) { Text(stringResource(Res.string.action_apply)) }
            }
        },
        dismissButton = {
            TextButton(onClick = { if (confirming) confirming = false else onDone() }) {
                Text(stringResource(if (confirming) Res.string.action_back else Res.string.action_cancel))
            }
        },
    )
}

@Composable
private fun ChecksumDialog(vm: MainViewModel, item: DownloadItem, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var type by remember { mutableStateOf(item.checksumType ?: ChecksumType.SHA256) }
    var expected by remember { mutableStateOf(item.checksumExpected.orEmpty()) }
    var busy by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(Res.string.action_verify)) },
        text = {
            Column {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    ChecksumType.entries.forEachIndexed { i, t ->
                        SegmentedButton(
                            selected = type == t,
                            onClick = { type = t },
                            shape = SegmentedButtonDefaults.itemShape(i, ChecksumType.entries.size),
                        ) { Text(t.algorithm.replace("SHA-", "SHA"), style = MaterialTheme.typography.labelSmall) }
                    }
                }
                Spacer(Modifier.height(12.dp))
                OutlinedTextField(
                    expected, { v -> expected = v.trim(); ChecksumType.guess(v)?.let { type = it } },
                    label = { Text(stringResource(Res.string.add_checksum)) }, singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
                if (busy) CircularProgressIndicator(Modifier.padding(top = 12.dp).size(24.dp))
                result?.let { actual ->
                    Spacer(Modifier.height(12.dp))
                    SelectionContainer { Text(actual, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)) }
                    if (expected.isNotBlank()) {
                        val ok = expected.equals(actual, ignoreCase = true)
                        Text(
                            stringResource(if (ok) Res.string.checksum_ok else Res.string.checksum_bad),
                            color = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
                            style = MaterialTheme.typography.titleSmall,
                        )
                    }
                }
            }
        },
        confirmButton = {
            TextButton(enabled = !busy, onClick = {
                busy = true
                scope.launch {
                    result = vm.verifyChecksum(item.id, type, expected) ?: "—"
                    busy = false
                }
            }) { Text(stringResource(Res.string.action_calculate)) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(stringResource(Res.string.action_close)) } },
    )
}

@Composable
private fun LimitsDialog(vm: MainViewModel, item: DownloadItem, onDone: () -> Unit) {
    var kb by remember { mutableStateOf(if (item.speedLimit > 0) (item.speedLimit / 1024).toString() else "") }
    var connections by remember { mutableFloatStateOf(item.connections.toFloat()) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(Res.string.action_limits)) },
        text = {
            Column {
                OutlinedTextField(
                    kb, { v -> kb = v.filter { it.isDigit() }.take(8) },
                    label = { Text(stringResource(Res.string.add_speed_limit)) },
                    supportingText = { Text(stringResource(Res.string.add_speed_limit_hint)) },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                )
                Spacer(Modifier.height(8.dp))
                Text(stringResource(Res.string.add_connections) + ": " + connections.toInt())
                Slider(connections, { connections = it }, valueRange = 1f..32f, steps = 30)
                Text(stringResource(Res.string.limits_connections_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        },
        confirmButton = {
            TextButton(onClick = {
                vm.setSpeedLimit(item.id, (kb.toLongOrNull() ?: 0) * 1024)
                vm.setConnections(item.id, connections.toInt())
                onDone()
            }) { Text(stringResource(Res.string.action_apply)) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

/**
 * IDM-style segment table: each segment's range, progress, speed, state and which connection it's on right now.
 * Segments are split as connections free up, so the segment count can exceed the connection count.
 * When collapsed only running segments show; the button at the top right shows all of them.
 */
@Composable
private fun PartsTable(threads: List<ThreadStats>, connections: Int, running: Boolean, serverLimit: Int, rangeThrottled: Boolean, sources: List<FileSource>, several: List<FileSource>) {
    val colors = MaterialTheme.colorScheme
    val isWorking = { t: ThreadStats -> t.state == ThreadState.RECEIVING || t.state == ThreadState.CONNECTING }
    val indexed = threads.withIndex().toList()
    val working = indexed.filter { isWorking(it.value) }
    val done = indexed.filter { it.value.state == ThreadState.DONE }
    val waiting = indexed.filter { !isWorking(it.value) && it.value.state != ThreadState.DONE }
    val refused = waiting.filter { it.value.state == ThreadState.REFUSED }
    val otherWaiting = waiting - refused.toSet()
    val receiving = working.count { it.value.state == ThreadState.RECEIVING }
    var expanded by rememberSaveable { mutableStateOf(false) }
    val collapsible = otherWaiting.isNotEmpty()
    val bring = remember { BringIntoViewRequester() }
    val scope = rememberCoroutineScope()
    val arrow by animateFloatAsState(if (expanded) 180f else 0f, label = "partsArrow")
    val toggle = {
        expanded = !expanded
        // The opened table is scrolled so it's fully visible when the animation ends.
        if (expanded) scope.launch { delay(350); bring.bringIntoView() }
    }
    // Refused and finished segments are always summarised in cards; the expanded view only lists segments waiting their
    // turn or stopped, one by one.
    val open = !collapsible || expanded
    var sort by rememberSaveable { mutableStateOf(PartSort.NUMBER) }
    var reversed by rememberSaveable { mutableStateOf(false) }
    val figures = { (i, t): IndexedValue<ThreadStats> ->
        val s = t.segment
        val len = if (s.end >= 0) (s.end - s.start + 1).coerceAtLeast(1) else 0L
        PartFigures(i, s.downloaded, if (len > 0) s.downloaded.toDouble() / len else null, t.speed.takeIf { t.state == ThreadState.RECEIVING })
    }
    val shown = rememberSortedParts(working, sort, reversed, figures)
    val listedAfterCard = rememberSortedParts(if (open) otherWaiting else emptyList(), sort, reversed, figures)
    val summarized = if (open) refused else waiting
    Card(Modifier.bringIntoViewRequester(bring), colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.heightIn(min = 40.dp)) {
                Text(stringResource(Res.string.detail_segments), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                Text(
                    stringResource(Res.string.threads_active, receiving, connections),
                    style = MaterialTheme.typography.labelMedium,
                    color = colors.onSurfaceVariant,
                    modifier = Modifier.padding(end = if (collapsible || threads.size > 1) 0.dp else 8.dp),
                )
                if (threads.size > 1) PartSortButton(sort, reversed) { by, turned -> sort = by; reversed = turned }
                if (collapsible) {
                    IconButton(onClick = toggle) {
                        Icon(
                            Icons.Default.ExpandMore,
                            stringResource(if (expanded) Res.string.action_collapse else Res.string.action_show_all),
                            Modifier.rotate(arrow),
                        )
                    }
                }
            }
            if (several.isEmpty() && (rangeThrottled || serverLimit > 0)) {
                Text(
                    if (rangeThrottled) stringResource(Res.string.range_throttled_note) else stringResource(Res.string.server_limit_note, serverLimit),
                    style = MaterialTheme.typography.bodySmall,
                    color = colors.tertiary,
                    modifier = Modifier.padding(end = 8.dp, bottom = 4.dp),
                )
            }
            Column(Modifier.padding(end = 8.dp).animateContentSize()) {
                if (several.isNotEmpty()) {
                    Text(stringResource(Res.string.parts_sources), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                    several.forEach { SourceRow(it) }
                    Text(
                        stringResource(Res.string.parts_connections), Modifier.padding(top = 4.dp),
                        style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant,
                    )
                }
                shown.forEachIndexed { row, (i, t) ->
                    ThreadRow(i, t, running, if (several.isEmpty()) null else sources.getOrNull(t.source)?.name)
                    if (row < shown.lastIndex) HorizontalDivider(color = colors.outlineVariant.copy(alpha = 0.4f))
                }
                if (summarized.isNotEmpty()) {
                    WaitingSummary(summarized.map { it.value }, running, Modifier.padding(top = if (shown.isEmpty()) 0.dp else 8.dp, bottom = 4.dp))
                }
                listedAfterCard.forEachIndexed { row, (i, t) ->
                    if (row > 0 || shown.isNotEmpty() && summarized.isEmpty()) HorizontalDivider(color = colors.outlineVariant.copy(alpha = 0.4f))
                    ThreadRow(i, t, running)
                }
                if (done.isNotEmpty()) {
                    DoneSummary(done.map { it.value }, Modifier.padding(top = 8.dp))
                }
                if (!open) {
                    Text(
                        stringResource(Res.string.parts_show_all),
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.primary,
                        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { toggle() }.padding(vertical = 10.dp),
                    )
                }
            }
        }
    }
}

private fun DownloadItem.isStream() =
    stream != null || mimeType == "application/vnd.apple.mpegurl" || mimeType == "application/dash+xml"

/** A stream's tracks (when it has several) and its connections in their fixed places, with the part each one fetches. */
@Composable
private fun StreamPartsTable(tracks: List<ThreadStats>, connections: List<StreamConnection>, trackParts: List<Pair<Int, Int>>) {
    val colors = MaterialTheme.colorScheme
    val receiving = connections.count { it.state == ThreadState.RECEIVING }
    val working = { i: Int -> connections.filter { it.state != ThreadState.IDLE && it.track == i } }
    var sort by rememberSaveable { mutableStateOf(PartSort.NUMBER) }
    var reversed by rememberSaveable { mutableStateOf(false) }
    val sorted = rememberSortedParts(connections.withIndex().toList(), sort, reversed) { (i, c) ->
        val busy = c.state != ThreadState.IDLE
        PartFigures(
            i, c.received.takeIf { busy }, if (busy && c.expected > 0) c.received.toDouble() / c.expected else null,
            c.speed.takeIf { c.state == ThreadState.RECEIVING },
        )
    }
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.heightIn(min = 40.dp)) {
                Text(
                    stringResource(Res.string.parts_tracks_and_connections),
                    style = MaterialTheme.typography.titleSmall,
                    modifier = Modifier.weight(1f),
                )
                Text(stringResource(Res.string.threads_active, receiving, connections.size.coerceAtLeast(1)), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                if (connections.size > 1) PartSortButton(sort, reversed) { by, turned -> sort = by; reversed = turned }
            }
            if (tracks.isNotEmpty()) {
                Text(stringResource(Res.string.parts_tracks), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant)
                tracks.forEachIndexed { i, t ->
                    val s = t.segment
                    val len = if (s.end >= 0) s.end - s.start + 1 else -1L
                    val on = working(i)
                    val held = t.state == ThreadState.REFUSED && on.isEmpty()
                    val left = (t.retryAt - System.currentTimeMillis()) / 1000
                    var title = if (i == 0) stringResource(Res.string.stream_video) else stringResource(Res.string.stream_audio, i)
                    trackParts.getOrNull(i)?.let { (done, all) -> title += " · " + stringResource(Res.string.parts_done_of, done, all) }
                    if (on.isNotEmpty()) title += " · " + pluralStringResource(Res.plurals.parts_connection_count, on.size, on.size)
                    StreamRow(
                        label = title,
                        fraction = if (len > 0) s.downloaded.toFloat() / len else -1f,
                        status = when {
                            t.state == ThreadState.DONE -> stringResource(Res.string.thread_done)
                            held && left > 0 -> stringResource(Res.string.parts_server_wait_for, durationText(left))
                            held -> stringResource(Res.string.parts_server_wait)
                            else -> speedText(on.sumOf { it.speed })
                        },
                        statusColor = when {
                            t.state == ThreadState.DONE -> colors.onSurfaceVariant
                            held -> colors.error
                            else -> colors.primary
                        },
                        bytes = if (len > 0) Format.bytes(s.downloaded) + " / " + Format.bytes(len) else Format.bytes(s.downloaded),
                    )
                }
                Text(stringResource(Res.string.parts_connections), style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant, modifier = Modifier.padding(top = 8.dp))
            }
            sorted.forEach { (i, c) ->
                val busy = c.state != ThreadState.IDLE
                var title = "#${i + 1}"
                if (busy && tracks.size > 1) {
                    title += " · " + if (c.track == 0) stringResource(Res.string.stream_video) else stringResource(Res.string.stream_audio, c.track)
                }
                if (busy) title += " · " + stringResource(Res.string.parts_segment, c.segment)
                val (state, color) = when (c.state) {
                    ThreadState.RECEIVING -> speedText(c.speed) to colors.primary
                    ThreadState.IDLE -> stringResource(Res.string.parts_waiting_for_segment) to colors.onSurfaceVariant
                    else -> stringResource(Res.string.thread_connecting) to colors.tertiary
                }
                val downloaded = if (c.parts > 0) " · " + pluralStringResource(Res.plurals.parts_downloaded, c.parts, c.parts) else ""
                StreamRow(
                    label = title,
                    fraction = when {
                        !busy -> 0f
                        c.expected > 0 -> c.received.toFloat() / c.expected
                        else -> -1f
                    },
                    status = state + downloaded,
                    statusColor = color,
                    bytes = when {
                        c.received <= 0 -> ""
                        c.expected > 0 -> Format.bytes(c.received) + " / " + Format.bytes(c.expected)
                        else -> Format.bytes(c.received)
                    },
                    showPercent = busy,
                )
            }
        }
    }
}

@Composable
private fun StreamRow(label: String, fraction: Float, status: String, statusColor: Color, bytes: String, showPercent: Boolean = true) {
    val colors = MaterialTheme.colorScheme
    Column(Modifier.padding(vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, Modifier.weight(1f), style = MaterialTheme.typography.labelMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (showPercent) {
                Text(if (fraction >= 0f) stringResource(Res.string.percent, (fraction * 100).toInt().coerceIn(0, 100)) else "—", style = MaterialTheme.typography.labelMedium)
            }
        }
        if (fraction >= 0f) {
            androidx.compose.material3.LinearProgressIndicator(progress = { fraction.coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth())
        } else {
            androidx.compose.material3.LinearProgressIndicator(Modifier.fillMaxWidth())
        }
        Row {
            Text(status, Modifier.weight(1f), style = MaterialTheme.typography.labelMedium, color = statusColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (bytes.isNotEmpty()) Text(bytes, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
        }
    }
}

/** A single-card summary of finished segments. */
@Composable
private fun DoneSummary(parts: List<ThreadStats>, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    val bytes = parts.sumOf { if (it.segment.end >= 0) it.segment.end - it.segment.start + 1 else it.segment.downloaded }
    Row(
        modifier.fillMaxWidth().clip(MaterialTheme.shapes.medium).background(colors.surfaceContainerHighest).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Default.CheckCircle, null, Modifier.size(20.dp), tint = colors.primary)
        Spacer(Modifier.width(10.dp))
        Text(pluralStringResource(Res.plurals.parts_done, parts.size, parts.size), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
        Text(Format.bytes(bytes), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
    }
}

/** A single-card summary of segments not running (refused, waiting their turn or stopped). */
@Composable
private fun WaitingSummary(parts: List<ThreadStats>, running: Boolean, modifier: Modifier = Modifier) {
    val colors = MaterialTheme.colorScheme
    val now = System.currentTimeMillis()
    val nextRetry = parts.filter { it.state == ThreadState.REFUSED && it.retryAt > now }.minOfOrNull { it.retryAt }
    val reply = parts.firstOrNull { it.state == ThreadState.REFUSED && it.error != null }?.error
    Column(
        modifier.fillMaxWidth().clip(MaterialTheme.shapes.medium).background(colors.surfaceContainerHighest).padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            pluralStringResource(if (running) Res.plurals.parts_waiting else Res.plurals.parts_stopped, parts.size, parts.size),
            style = MaterialTheme.typography.titleSmall,
            color = if (reply != null) colors.error else colors.onSurface,
        )
        if (running) {
            Text(
                if (nextRetry != null) stringResource(Res.string.parts_retry_in, durationText((nextRetry - now) / 1000))
                else stringResource(Res.string.parts_takeover),
                style = MaterialTheme.typography.bodySmall,
                color = colors.onSurfaceVariant,
            )
        }
        if (reply != null) {
            Text(stringResource(Res.string.error_server_reply), style = MaterialTheme.typography.labelSmall, color = colors.onSurfaceVariant)
            Text(reply, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace), color = colors.onSurface)
        }
    }
}

@Composable
private fun onConnection(worker: Int, text: String): String =
    if (worker >= 0) stringResource(Res.string.part_on_connection, worker + 1, text) else text

@Composable
private fun SourceRow(s: FileSource) {
    val colors = MaterialTheme.colorScheme
    val receiving = s.connections > 0
    val state = when {
        s.unused -> stringResource(Res.string.source_unused)
        receiving -> speedText(s.speed) + " · " + pluralStringResource(Res.plurals.parts_connection_count, s.connections, s.connections)
        else -> stringResource(Res.string.source_waiting)
    }
    Column(Modifier.padding(vertical = 6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                s.name, Modifier.weight(1f), style = MaterialTheme.typography.labelMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
                color = if (s.unused) colors.onSurfaceVariant else colors.onSurface,
            )
            Text(Format.bytes(s.downloaded), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant, maxLines = 1)
        }
        Text(
            if (s.limit > 0) state + " · " + stringResource(Res.string.source_limit, s.limit) else state,
            style = MaterialTheme.typography.labelMedium,
            color = if (s.unused) colors.error else if (receiving) colors.primary else colors.onSurfaceVariant,
        )
        s.error?.takeIf { s.unused }?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant) }
    }
}

@Composable
private fun ThreadRow(index: Int, t: ThreadStats, running: Boolean, source: String? = null) {
    val colors = MaterialTheme.colorScheme
    val s = t.segment
    val len = if (s.end >= 0) (s.end - s.start + 1).coerceAtLeast(1) else -1L
    val (stateText, stateColor) = when (t.state) {
        ThreadState.RECEIVING -> onConnection(t.worker, speedText(t.speed)) to colors.primary
        ThreadState.CONNECTING -> onConnection(t.worker, stringResource(Res.string.thread_connecting)) to colors.tertiary
        ThreadState.REFUSED -> {
            val left = (t.retryAt - System.currentTimeMillis()) / 1000
            (if (left > 0) stringResource(Res.string.thread_refused_wait, durationText(left)) else stringResource(Res.string.thread_refused)) to colors.error
        }
        ThreadState.IDLE -> stringResource(
            when {
                !running -> Res.string.thread_stopped
                s.downloaded > 0 -> Res.string.thread_handover
                else -> Res.string.thread_queued
            }
        ) to colors.onSurfaceVariant
        ThreadState.DONE -> stringResource(Res.string.thread_done) to colors.onSurfaceVariant
    }
    val dim = t.state != ThreadState.RECEIVING && t.state != ThreadState.CONNECTING
    Column(Modifier.padding(vertical = 6.dp)) {
        source?.let {
            Text(
                it, Modifier.padding(start = 36.dp), style = MaterialTheme.typography.labelSmall, color = colors.onSurfaceVariant,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "#${index + 1}", Modifier.width(36.dp), style = MaterialTheme.typography.labelMedium,
                color = if (dim) colors.onSurfaceVariant else colors.onSurface,
            )
            if (len > 0) {
                SegmentMap(listOf(s.copy(start = 0, end = len - 1, position = s.downloaded)), len, Modifier.weight(1f).height(8.dp), done = t.state == ThreadState.DONE)
            } else {
                androidx.compose.material3.LinearProgressIndicator(Modifier.weight(1f))
            }
            Text(
                if (len > 0) stringResource(Res.string.percent, (s.downloaded * 100 / len).coerceIn(0, 100)) else "—",
                Modifier.width(48.dp).padding(start = 8.dp),
                style = MaterialTheme.typography.labelMedium,
            )
        }
        val bytes = when {
            t.state == ThreadState.DONE && len > 0 -> Format.bytes(len)
            s.downloaded > 0 -> Format.bytes(s.downloaded) + (if (len > 0) " / " + Format.bytes(len) else "")
            else -> null
        }
        if (t.state == ThreadState.RECEIVING) {
            Row(Modifier.padding(start = 36.dp, top = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stateText, style = MaterialTheme.typography.labelMedium, color = stateColor, modifier = Modifier.weight(1f))
                bytes?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant, maxLines = 1) }
            }
        } else {
            Text(stateText, Modifier.padding(start = 36.dp, top = 2.dp), style = MaterialTheme.typography.labelMedium, color = stateColor)
            bytes?.let {
                Text(it, Modifier.padding(start = 36.dp), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant, maxLines = 1)
            }
        }
    }
}

/** Explains the error in plain words, together with the server's own response. */
@Composable
internal fun ErrorCard(item: DownloadItem, verified: Boolean, onVerify: () -> Unit) {
    val retrying = item.status == DownloadStatus.CONNECTING && item.errorMessage != null
    if (item.errorKind == null && !retrying || item.waitsForDevice) return
    val code = httpCodeOf(item.errorMessage)
    val explanation = when {
        item.errorKind == ErrorKind.CHALLENGE -> stringResource(Res.string.detail_challenge_hint)
        item.errorKind == ErrorKind.QUOTA -> stringResource(Res.string.detail_quota_hint)
        code != null -> httpExplanation(code)
        item.errorKind == ErrorKind.LINK_EXPIRED -> stringResource(Res.string.detail_link_expired_hint)
        else -> null
    }
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = if (retrying) colors.tertiaryContainer else colors.errorContainer)) {
        val onColor = if (retrying) colors.onTertiaryContainer else colors.onErrorContainer
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                if (retrying) stringResource(Res.string.error_retrying) else failureLabel(item),
                style = MaterialTheme.typography.titleSmall, color = onColor,
            )
            explanation?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = onColor) }
            item.errorMessage?.takeIf { item.offerEnded == null }?.let {
                Text(stringResource(Res.string.error_server_reply), style = MaterialTheme.typography.labelMedium, color = onColor.copy(alpha = 0.8f))
                SelectionContainer {
                    Text(it, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace), color = onColor)
                }
            }
            if (item.errorKind == ErrorKind.CHALLENGE || !verified && asksVerification(item.errorMessage)) VerifyButton(onVerify)
        }
    }
}

private fun asksVerification(reply: String?): Boolean =
    reply != null && listOf("captcha", "cloudflare", "challenge").any { reply.contains(it, ignoreCase = true) }

@Composable
private fun VerifyButton(onClick: () -> Unit) {
    FilledTonalButton(onClick = onClick) {
        Icon(Icons.Default.VerifiedUser, null, Modifier.size(18.dp))
        Spacer(Modifier.width(8.dp))
        Text(stringResource(Res.string.verify_open))
    }
}
