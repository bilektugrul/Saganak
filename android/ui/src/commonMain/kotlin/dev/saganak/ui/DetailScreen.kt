package dev.saganak.ui

import androidx.compose.foundation.Image
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.runtime.produceState
import dev.saganak.engine.FileNames
import dev.saganak.engine.FileCategory
import dev.saganak.core.str
import androidx.compose.material.icons.outlined.Layers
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.material.icons.automirrored.filled.List
import dev.saganak.engine.ResumeSupport
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import androidx.compose.foundation.pager.rememberPagerState
import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSegmentStatus
import kotlin.math.roundToLong
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map

@Composable
fun DetailScreen(
    vm: MainViewModel, id: Long, onOpenLog: () -> Unit, onVerify: () -> Unit, onOpenRules: (String) -> Unit, onBack: () -> Unit,
) {
    sentIdOf(id)?.let {
        SendDetailScreen(vm, it, onBack)
        return
    }
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    val missingIds by vm.missing.collectAsStateWithLifecycle()
    val missing = item != null && item.status == DownloadStatus.COMPLETED && item.id in missingIds
    val pickFile = LocalPlatformUi.current.rememberFilePicker { ref, saf -> vm.relocate(id, ref, saf) }
    LaunchedEffect(id) { vm.checkMissing() }
    when {
        item == null -> NoDetails(onBack)
        item.isTorrent -> TorrentDetailScreen(vm, item, missing, pickFile, onOpenLog, onOpenRules, onBack)
        else -> DownloadDetailScreen(vm, item, missing, pickFile, onOpenLog, onVerify, onOpenRules, onBack)
    }
}

@Composable
internal fun NoDetails(onBack: () -> Unit) = Scaffold(topBar = { DetailTopBar(onBack, null, null, emptyList()) {} }) { padding ->
    Text(stringResource(Res.string.detail_missing), Modifier.padding(padding).padding(24.dp))
}

private enum class Asked { DELETE, RESTART, REFRESH_LINK, CHECKSUM, LIMITS, MIRRORS, DIAGNOSE, MERGE }

/** A download from a server or from a device. */
@Composable
private fun DownloadDetailScreen(
    vm: MainViewModel, item: DownloadItem, missing: Boolean, onFindFile: () -> Unit, onOpenLog: () -> Unit, onVerify: () -> Unit,
    onOpenRules: (String) -> Unit, onBack: () -> Unit,
) {
    val id = item.id
    val platform = LocalPlatformUi.current
    val live by remember(id) { vm.live.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(vm.live.value[id])
    val verifiedIds by vm.verified.collectAsStateWithLifecycle()
    val verified = id in verifiedIds || item.options.cookies?.contains("cf_clearance=") == true
    val sender = senderName(vm.controller, item)
    val sendTo = rememberDeviceSender(vm.controller) {}
    var asked by remember { mutableStateOf<Asked?>(null) }

    val tabs = detailTabs(item)
    val pager = rememberPagerState { tabs.size }
    val open = tabs.getOrElse(pager.settledPage) { DetailTab.STATUS }
    val running = item.status.isRunning || item.status.isPending
    val review = item.status == DownloadStatus.REVIEW
    val parts = rememberStreamParts(
        vm, id, running, shown = if (open == DetailTab.STATUS) review else item.hasParts && open != DetailTab.INFO,
    )
    val actions = downloadActions(item, missing, recording = live?.recording == true, paired = sendLabel(vm.controller) != null)

    fun act(action: DetailAction) {
        val ids = listOf(id)
        when (action) {
            DetailAction.PAUSE, DetailAction.STOP_RECORDING -> vm.pause(ids)
            DetailAction.RESUME, DetailAction.RETRY, DetailAction.RETRY_FAILED_PARTS -> vm.resume(ids)
            DetailAction.OPEN -> platform.open(item)
            DetailAction.COPY_LINK -> platform.copy(item.url)
            DetailAction.SEND ->
                if (item.isOneFile && !missing) vm.askWhereTo(listOf(item)) else sendTo { device -> vm.controller.sendDownloads(device, ids) }
            DetailAction.LIMITS -> asked = Asked.LIMITS
            DetailAction.MIRRORS -> asked = Asked.MIRRORS
            DetailAction.REFRESH_LINK -> asked = Asked.REFRESH_LINK
            DetailAction.RESTART -> asked = Asked.RESTART
            DetailAction.DIAGNOSE -> asked = Asked.DIAGNOSE
            DetailAction.VERIFY -> asked = Asked.CHECKSUM
            DetailAction.MERGE -> asked = Asked.MERGE
            else -> Unit
        }
    }

    DetailPage(
        tabs, pager, item.fileName,
        topBar = {
            DetailTopBar(
                onBack, onShare = if (item.fromDevice == null || item.isOneFile) ({ platform.share(item) }) else null,
                onDelete = { asked = Asked.DELETE }, menu = actions.menu, onAction = ::act,
            )
        },
        progress = { downloadProgress(item, live, missing, parts.all.takeIf { review }.orEmpty()) },
    ) { tab, side ->
        when (tab) {
            DetailTab.STREAM -> StreamPage(vm, id, running, parts, side)
            DetailTab.SOURCES -> if (item.hasParts) StreamSourcesPage(parts, side) else SourcesPage(item, live, side) { asked = Asked.MIRRORS }
            DetailTab.INFO -> InfoPage(vm, item, live, sender, side, onOpenLog)
            else -> StatusColumn(side) {
                val wrong = item.errorKind != null && !item.waitsForDevice
                DetailHead(
                    if (item.fromDevice != null) Icons.Outlined.InstallMobile else categoryIcon(item.category), item.fileName,
                    if (missing) stringResource(Res.string.file_missing)
                    else if (wrong && item.status == DownloadStatus.CONNECTING) failureLabel(item)
                    else receivedLabel(item, sender),
                    failed = wrong || missing || review,
                )
                val merge = live?.merge
                if (merge != null) MergeCard(merge)
                else ProgressCard(downloadProgress(item, live, missing, parts.all.takeIf { review }.orEmpty()))
                if (missing) MissingCard(
                    onFindFile, onRestart = if (item.givenOnce) null else ({ asked = Asked.RESTART }), onRemove = { asked = Asked.DELETE },
                )
                HoldCard(vm, item, onOpenRules)
                if (review && parts.failed.isNotEmpty()) NoticeCard(
                    stringResource(Res.string.stream_review_title, parts.failed.size), stringResource(Res.string.stream_review_text),
                )
                ErrorCard(item, verified, onVerify)
                ActionTiles(actions.tiles, enabled = { it != DetailAction.MERGE || parts.failed.isNotEmpty() }, onAction = ::act)
                when {
                    item.status == DownloadStatus.COMPLETED -> {
                        if (!missing) Preview(item)
                        DetailCard {
                            CardTitle(stringResource(Res.string.figure_transfer))
                            FigureTable(finishedFigures(item))
                        }
                    }
                    merge == null && !review -> Connections(item, live)
                }
            }
        }
    }

    val done = { asked = null }
    when (asked) {
        Asked.DELETE -> DeleteDialog(1, onConfirm = { mode ->
            vm.delete(listOf(id), mode)
            done()
            if (mode != DeleteMode.FILES) onBack()
        }, onDismiss = done)
        Asked.RESTART -> RestartDialog(1, downloadedOf(item, live), onConfirm = { vm.restart(listOf(id)); done() }, onDismiss = done)
        Asked.REFRESH_LINK -> RefreshLinkDialog(vm, item, done)
        Asked.CHECKSUM -> ChecksumDialog(vm, item, done)
        Asked.LIMITS -> LimitsDialog(vm, item, done)
        Asked.MIRRORS -> MirrorsDialog(vm, item, done)
        Asked.DIAGNOSE -> DiagnoseDialog(vm, item, done)
        Asked.MERGE -> MergeDialog(parts.failed, onConfirm = { vm.mergeStream(id); done() }, onDismiss = done)
        null -> Unit
    }
}

/** A finished picture. */
@Composable
private fun Preview(item: DownloadItem) {
    if (FileNames.categoryOf(item.fileName, item.mimeType) != FileCategory.IMAGE) return
    val platform = LocalPlatformUi.current
    val preview by produceState<ImageBitmap?>(null, item.id, item.fileRef) { value = platform.previewImage(item, 1600) }
    preview?.let {
        DetailCard {
            Image(it, contentDescription = item.fileName, contentScale = ContentScale.Fit, modifier = Modifier.fillMaxWidth().heightIn(max = 360.dp))
        }
    }
}

/** The connections a download may open now. */
private fun allowedConnections(item: DownloadItem, live: LiveStats?): Int =
    if (item.singleReason() != null || live?.rangeThrottled == true && live.severalSources.isEmpty()) 1 else item.connections

/** How many connections work, and how many could. */
private fun workingConnections(item: DownloadItem, live: LiveStats?): Pair<Int, Int> {
    val allowed = allowedConnections(item, live)
    if (live == null) return 0 to allowed
    if (live.streamConnections.isNotEmpty()) return live.streamConnections.count { it.state == ThreadState.RECEIVING } to live.streamConnections.size
    val working = if (live.threads.isEmpty()) live.connections else live.threads.count { it.state == ThreadState.RECEIVING }
    return working to maxOf(working, allowed)
}

@Composable
private fun averageText(item: DownloadItem, live: LiveStats?): String {
    val average = live?.average ?: if (item.activeMs >= 1000) (item.downloadedBytes.toDouble() * 1000 / item.activeMs).toLong() else 0L
    return if (average > 0) speedText(average) else "—"
}

private val StreamSegmentInfo.here get() = status == StreamSegmentStatus.DONE || status == StreamSegmentStatus.MERGED

/** The stretches of a stream that are here, each part taking the same room. */
fun partFills(parts: List<StreamSegmentInfo>): List<Fill> {
    val fills = mutableListOf<Fill>()
    var from = -1
    for (i in 0..parts.size) {
        val here = i < parts.size && parts[i].here
        if (here && from < 0) from = i
        if (!here && from >= 0) {
            fills += Fill(from.toFloat() / parts.size, i.toFloat() / parts.size)
            from = -1
        }
    }
    return fills
}

/** [reviewed]: every part of a stream that waits to be looked at, once they are read. */
@Composable
private fun downloadProgress(item: DownloadItem, live: LiveStats?, missing: Boolean, reviewed: List<StreamSegmentInfo>): Progress {
    val downloaded = downloadedOf(item, live)
    val total = totalOf(item, live)
    val connections = stringResource(Res.string.detail_connections)
    val average = stringResource(Res.string.detail_average_speed) to averageText(item, live)
    val failed = item.status == DownloadStatus.FAILED || item.errorKind != null && !item.waitsForDevice || missing
    if (item.status == DownloadStatus.COMPLETED) return Progress(
        stringResource(Res.string.thread_done), Format.bytes(if (total > 0) total else downloaded), 1f, fillTo(1f),
        listOf(
            average,
            stringResource(Res.string.figure_active) to timeText(item.activeMs),
            stringResource(Res.string.info_finished) to clockTime(item.finishedAt),
            connections to allowedConnections(item, null).toString(),
        ),
        failed = failed,
    )
    if (item.status == DownloadStatus.REVIEW) {
        val here = reviewed.count { it.here }
        val lost = reviewed.filter { it.status == StreamSegmentStatus.FAILED }
        val known = reviewed.isNotEmpty()
        val fraction = if (known) here.toFloat() / reviewed.size else if (total > 0) downloaded.toFloat() / total else 0f
        return Progress(
            stringResource(Res.string.percent, (fraction * 100).toInt().coerceAtMost(100)), Format.bytes(downloaded), fraction,
            if (known) partFills(reviewed) else fillTo(fraction),
            listOf(
                stringResource(Res.string.stream_count_done) to if (known) here.toString() else "—",
                stringResource(Res.string.stream_count_failed) to if (known) lost.size.toString() else "—",
                stringResource(Res.string.stream_total) to if (known) reviewed.size.toString() else "—",
                stringResource(Res.string.stream_gap) to if (known) durationText(lost.sumOf { it.duration }.roundToLong()) else "—",
            ),
            failed = true,
        )
    }
    live?.merge?.let { m ->
        val merged = if (m.total > 0) (m.done.toFloat() / m.total).coerceIn(0f, 1f) else 0f
        return Progress(
            if (m.total > 0) stringResource(Res.string.percent, (merged * 100).toInt()) else "…", "", merged, fillTo(merged), emptyList(), speedText(m.speed),
        )
    }
    val fraction = if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f
    val segments = if (item.isStream()) emptyList<SegmentState>() else live?.segments?.ifEmpty { null } ?: item.segmentStates
    val speed = live?.let { speedText(it.speed) }
    val (working, allowed) = workingConnections(item, live)
    return Progress(
        if (total > 0) stringResource(Res.string.percent, downloaded * 100 / total) else Format.bytes(downloaded),
        if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else stringResource(Res.string.size_unknown),
        fraction, segmentFills(segments, total).ifEmpty { fillTo(fraction) },
        listOfNotNull(
            stringResource(Res.string.detail_speed) to (speed ?: "—"),
            average.takeUnless { live?.recording == true },
            if (live?.recording == true) stringResource(Res.string.live_recorded) to Format.clock(live.recordingMs)
            else stringResource(Res.string.detail_eta) to (live?.eta?.takeIf { it >= 0 }?.let { durationText(it) } ?: "—"),
            connections to "$working / $allowed",
        ),
        speed, live?.history, failed = failed,
    )
}

@Composable
private fun finishedFigures(item: DownloadItem): List<Figure> = listOf(
    Figure(stringResource(Res.string.torrent_downloaded), Format.bytes(if (item.totalBytes > 0) item.totalBytes else item.downloadedBytes)),
    Figure(stringResource(Res.string.figure_active), timeText(item.activeMs)),
    Figure(stringResource(Res.string.info_created), formatDate(item.createdAt)),
    Figure(stringResource(Res.string.info_finished), if (item.finishedAt > 0) formatDate(item.finishedAt) else "—"),
)

/** The figures of a download as a table, with what is too long for it in rows of their own, and its log. */
@Composable
private fun InfoPage(vm: MainViewModel, item: DownloadItem, live: LiveStats?, sender: String?, side: Dp, onOpenLog: () -> Unit) = TabColumn(side) {
    val platform = LocalPlatformUi.current

    @Composable
    fun row(label: String, value: String, mono: Boolean = false) = InfoRow(label, value, mono, inset = 0.dp) { platform.copy(value) }
    DetailCard {
        CardTitle(stringResource(Res.string.torrent_tab_info))
        FigureTable(fileInfo(item, live))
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
    LogCard(vm, item.id, onOpenLog)
}

@Composable
private fun fileInfo(item: DownloadItem, live: LiveStats?): List<Figure> = listOf(
    Figure(
        stringResource(Res.string.info_size), if (item.totalBytes >= 0) Format.bytes(item.totalBytes) else "—",
        item.totalBytes.takeIf { it >= 1024 }?.let { "$it B" },
    ),
    Figure(stringResource(Res.string.info_type), item.mimeType ?: "—"),
    Figure(stringResource(Res.string.info_created), formatDate(item.createdAt)),
    Figure(stringResource(Res.string.info_finished), if (item.finishedAt > 0) formatDate(item.finishedAt) else "—"),
    Figure(stringResource(Res.string.figure_active), timeText(activeOf(item, live))),
    Figure(stringResource(Res.string.info_speed_limit), if (item.speedLimit > 0) speedText(item.speedLimit) else stringResource(Res.string.unlimited)),
    Figure(
        stringResource(Res.string.detail_connections), item.connections.toString(),
        live?.let { stringResource(Res.string.figure_working, workingConnections(item, it).first) },
    ),
    Figure(
        stringResource(Res.string.info_resume),
        when (item.resumeSupport) {
            ResumeSupport.SUPPORTED -> stringResource(Res.string.figure_yes)
            ResumeSupport.NOT_SUPPORTED -> stringResource(Res.string.figure_no)
            ResumeSupport.UNKNOWN -> "—"
        },
    ),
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
    Card(shape = MaterialTheme.shapes.large, colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer, contentColor = MaterialTheme.colorScheme.onErrorContainer)) {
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

/** The time of day; a dash for 0. */
internal fun clockTime(ms: Long): String = if (ms > 0) DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(ms)) else "—"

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
    Card(shape = MaterialTheme.shapes.large, colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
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
            ProgressBar(fillTo(progress), fraction, 12.dp)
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

/** Long values (signed links etc.) are shortened to two lines; "Show all" expands and collapses them. */
@Composable
internal fun InfoRow(
    label: String, value: String, mono: Boolean = false, inset: Dp = 16.dp, onLongClick: (() -> Unit)? = null,
) {
    var expanded by remember(value) { mutableStateOf(false) }
    var overflows by remember(value) { mutableStateOf(false) }
    val haptics = LocalHapticFeedback.current
    val rowModifier = if (onLongClick == null) Modifier else Modifier.onSecondaryClick(onLongClick).combinedClickable(
        onClick = {},
        onLongClick = { haptics.performHapticFeedback(HapticFeedbackType.LongPress); onLongClick() },
    )
    Column(
        rowModifier.fillMaxWidth().padding(horizontal = inset, vertical = 6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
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

/** What the connections of a download that isn't finished do. */
@Composable
private fun Connections(item: DownloadItem, live: LiveStats?) {
    val threads = live?.threads?.takeIf { it.isNotEmpty() }
        ?: item.segmentStates.sortedBy { it.start }.map { ThreadStats(it, 0, if (it.done) ThreadState.DONE else ThreadState.IDLE) }
    when {
        threads.isEmpty() -> Unit
        item.isStream() && (live == null || live.streamConnections.isNotEmpty()) -> {
            TracksCard(threads, live)
            if (live != null) StreamConnectionsCard(live.streamConnections, severalTracks = threads.size > 1)
        }
        else -> PartsTable(
            threads, allowedConnections(item, live),
            running = live != null, serverLimit = live?.serverLimit ?: 0, rangeThrottled = live?.rangeThrottled == true,
            sources = live?.sources.orEmpty(), several = live?.severalSources.orEmpty().isNotEmpty(),
        )
    }
}

/** More stopped parts than this are shown only when asked for. */
private const val STOPPED_SHOWN = 8

/**
 * IDM-style segment table: each segment's progress, speed, state and which connection it's on right now.
 * Segments are split as connections free up, so the segment count can exceed the connection count.
 * When collapsed only running segments show; the button at the top right shows all of them.
 */
@Composable
private fun PartsTable(
    threads: List<ThreadStats>, connections: Int, running: Boolean, serverLimit: Int, rangeThrottled: Boolean, sources: List<FileSource>, several: Boolean,
) {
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
    val collapsible = otherWaiting.isNotEmpty() && (running || otherWaiting.size > STOPPED_SHOWN)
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
        PartFigures(
            if (isWorking(t) && t.worker >= 0) t.worker else threads.size + i,
            s.downloaded, if (len > 0) s.downloaded.toDouble() / len else null, t.speed.takeIf { t.state == ThreadState.RECEIVING },
        )
    }
    val shown = rememberSortedParts(working, sort, reversed, figures)
    val listedAfterCard = rememberSortedParts(if (open) otherWaiting else emptyList(), sort, reversed, figures)
    val summarized = if (open) refused else waiting
    DetailCard(Modifier.bringIntoViewRequester(bring)) {
        CardTitle(
            stringResource(Res.string.parts_connections), stringResource(Res.string.working_of, receiving, connections),
            button = if (threads.size > 1 || collapsible) ({
                if (threads.size > 1) PartSortButton(sort, reversed) { by, turned -> sort = by; reversed = turned }
                if (collapsible) IconButton(onClick = toggle) {
                    Icon(
                        Icons.Default.ExpandMore,
                        stringResource(if (expanded) Res.string.action_collapse else Res.string.action_show_all),
                        Modifier.rotate(arrow),
                    )
                }
            }) else null,
        )
        if (!several && (rangeThrottled || serverLimit > 0)) Text(
            if (rangeThrottled) stringResource(Res.string.range_throttled_note) else stringResource(Res.string.server_limit_note, serverLimit),
            style = MaterialTheme.typography.bodySmall, color = colors.tertiary, modifier = Modifier.padding(bottom = 4.dp),
        )
        Column(Modifier.animateContentSize()) {
            shown.forEachIndexed { row, (i, t) ->
                if (row > 0) RowDivider()
                ThreadRow(i, t, running, if (several) sources.getOrNull(t.source)?.name else null)
            }
            if (summarized.isNotEmpty()) {
                WaitingSummary(summarized.map { it.value }, running, Modifier.padding(top = if (shown.isEmpty()) 0.dp else 8.dp, bottom = 4.dp))
            }
            listedAfterCard.forEachIndexed { row, (i, t) ->
                if (row > 0 || shown.isNotEmpty() && summarized.isEmpty()) RowDivider()
                ThreadRow(i, t, running)
            }
            if (done.isNotEmpty()) DoneSummary(done.map { it.value }, Modifier.padding(top = 8.dp))
            if (!open) Text(
                stringResource(Res.string.parts_show_all),
                style = MaterialTheme.typography.labelLarge, color = colors.primary,
                modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { toggle() }.padding(vertical = 14.dp),
            )
        }
    }
}

private fun DownloadItem.isStream() = stream != null || hasParts

/** A stream's tracks, each with what is here of it. */
@Composable
private fun TracksCard(tracks: List<ThreadStats>, live: LiveStats?) = DetailCard {
    val colors = MaterialTheme.colorScheme
    val connections = live?.streamConnections.orEmpty()
    CardTitle(stringResource(Res.string.parts_tracks), pluralStringResource(Res.plurals.tracks_count, tracks.size, tracks.size))
    tracks.forEachIndexed { i, t ->
        val s = t.segment
        val len = if (s.end >= 0) s.end - s.start + 1 else -1L
        val on = connections.filter { it.state != ThreadState.IDLE && it.track == i }
        val held = t.state == ThreadState.REFUSED && on.isEmpty()
        val left = (t.retryAt - System.currentTimeMillis()) / 1000
        if (i > 0) RowDivider()
        PartRow(
            if (i == 0) stringResource(Res.string.stream_video) else stringResource(Res.string.stream_audio, i),
            when {
                live == null && t.state != ThreadState.DONE -> stringResource(Res.string.thread_stopped)
                t.state == ThreadState.DONE -> stringResource(Res.string.thread_done)
                held && left > 0 -> stringResource(Res.string.parts_server_wait_for, durationText(left))
                held -> stringResource(Res.string.parts_server_wait)
                else -> speedText(on.sumOf { it.speed })
            },
            fraction = if (len > 0) s.downloaded.toFloat() / len else if (live == null) 0f else -1f,
            left = listOfNotNull(
                if (len > 0) stringResource(Res.string.percent, (s.downloaded * 100 / len).coerceIn(0, 100)) else null,
                live?.trackParts?.getOrNull(i)?.let { (done, all) -> stringResource(Res.string.parts_done_of, done, all) },
                if (on.isNotEmpty()) pluralStringResource(Res.plurals.parts_connection_count, on.size, on.size) else null,
            ).joinToString(" · "),
            right = if (len > 0) Format.bytes(s.downloaded) + " / " + Format.bytes(len) else Format.bytes(s.downloaded),
            valueColor = if (held) colors.error else if (on.isEmpty()) colors.onSurfaceVariant else colors.onSurface,
        )
    }
}

/** A stream's connections in their fixed places, with the part each one fetches. */
@Composable
private fun StreamConnectionsCard(connections: List<StreamConnection>, severalTracks: Boolean) = DetailCard {
    val colors = MaterialTheme.colorScheme
    val receiving = connections.count { it.state == ThreadState.RECEIVING }
    var sort by rememberSaveable { mutableStateOf(PartSort.NUMBER) }
    var reversed by rememberSaveable { mutableStateOf(false) }
    val sorted = rememberSortedParts(connections.withIndex().toList(), sort, reversed) { (i, c) ->
        val busy = c.state != ThreadState.IDLE
        PartFigures(
            i, c.received.takeIf { busy }, if (busy && c.expected > 0) c.received.toDouble() / c.expected else null,
            c.speed.takeIf { c.state == ThreadState.RECEIVING },
        )
    }
    CardTitle(
        stringResource(Res.string.parts_connections), stringResource(Res.string.working_of, receiving, connections.size),
        button = if (connections.size > 1) ({ PartSortButton(sort, reversed) { by, turned -> sort = by; reversed = turned } }) else null,
    )
    sorted.forEachIndexed { row, (i, c) ->
        val busy = c.state != ThreadState.IDLE
        val track = when {
            !busy || !severalTracks -> null
            c.track == 0 -> stringResource(Res.string.stream_video)
            else -> stringResource(Res.string.stream_audio, c.track)
        }
        if (row > 0) RowDivider()
        PartRow(
            stringResource(Res.string.connection_number, i + 1),
            when (c.state) {
                ThreadState.RECEIVING -> speedText(c.speed)
                ThreadState.IDLE -> stringResource(Res.string.parts_waiting_for_segment)
                else -> stringResource(Res.string.thread_connecting)
            },
            fraction = when {
                !busy -> 0f
                c.expected > 0 -> c.received.toFloat() / c.expected
                else -> -1f
            },
            left = listOfNotNull(
                track,
                if (busy) stringResource(Res.string.parts_segment, c.segment) else null,
                if (c.parts > 0) pluralStringResource(Res.plurals.parts_downloaded, c.parts, c.parts) else null,
            ).joinToString(" · "),
            right = when {
                c.received <= 0 -> null
                c.expected > 0 -> Format.bytes(c.received) + " / " + Format.bytes(c.expected)
                else -> Format.bytes(c.received)
            },
            valueColor = when (c.state) {
                ThreadState.RECEIVING -> colors.onSurface
                ThreadState.IDLE -> colors.onSurfaceVariant
                else -> colors.tertiary
            },
        )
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

/** The servers a file comes from: while it runs with what each gives, otherwise only those known. */
@Composable
private fun SourcesPage(item: DownloadItem, live: LiveStats?, side: Dp, onEdit: () -> Unit) = TabColumn(side) {
    val running = live?.sources.orEmpty().withIndex().filterNot { it.value.removed }
    val known = listOf(item.finalUrl ?: item.url) + item.mirrors
    val count = if (running.isEmpty()) known.size else running.size
    DetailCard {
        CardTitle(stringResource(Res.string.parts_sources), pluralStringResource(Res.plurals.sources_count, count, count))
        running.forEachIndexed { row, (i, source) ->
            if (row > 0) RowDivider()
            SourceRow(source, main = i == 0)
        }
        if (running.isEmpty()) known.forEachIndexed { i, url ->
            if (i > 0) RowDivider()
            PartRow(hostOf(url), stringResource(if (i == 0) Res.string.source_main else Res.string.source_mirror), valueColor = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (item.status != DownloadStatus.COMPLETED) FilledTonalButton(onEdit, Modifier.padding(top = 8.dp)) {
            Text(stringResource(Res.string.sources_edit))
        }
    }
}

fun hostOf(url: String): String = url.substringAfter("://").substringBefore('/').substringBefore('?').substringAfterLast('@').ifEmpty { url }

@Composable
private fun SourceRow(s: FileSource, main: Boolean) {
    val colors = MaterialTheme.colorScheme
    PartRow(
        s.name,
        when {
            s.unused -> stringResource(Res.string.source_unused)
            s.connections > 0 -> speedText(s.speed)
            else -> stringResource(Res.string.source_waiting)
        },
        left = listOfNotNull(
            if (s.connections > 0 && !s.unused) pluralStringResource(Res.plurals.parts_connection_count, s.connections, s.connections) else null,
            if (s.limit > 0) stringResource(Res.string.source_limit, s.limit) else null,
            stringResource(if (main) Res.string.source_main else Res.string.source_mirror),
        ).joinToString(" · "),
        right = Format.bytes(s.downloaded),
        valueColor = if (s.unused) colors.error else if (s.connections > 0) colors.onSurface else colors.onSurfaceVariant,
    )
    s.error?.takeIf { s.unused }?.let {
        Text(it, Modifier.padding(bottom = 10.dp), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
    }
}

@Composable
private fun ThreadRow(index: Int, t: ThreadStats, running: Boolean, source: String? = null) {
    val colors = MaterialTheme.colorScheme
    val s = t.segment
    val len = if (s.end >= 0) (s.end - s.start + 1).coerceAtLeast(1) else -1L
    val (state, color) = when (t.state) {
        ThreadState.RECEIVING -> speedText(t.speed) to colors.onSurface
        ThreadState.CONNECTING -> stringResource(Res.string.thread_connecting) to colors.tertiary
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
    val waits = running && (t.state == ThreadState.REFUSED || t.state == ThreadState.IDLE)
    val part = stringResource(Res.string.part_number, index + 1)
    val connected = t.worker >= 0 && (t.state == ThreadState.RECEIVING || t.state == ThreadState.CONNECTING)
    PartRow(
        if (connected) stringResource(Res.string.connection_number, t.worker + 1) else part,
        // What a waiting part waits for takes more room than there is beside the name.
        if (waits) "" else state,
        fraction = if (len > 0) s.downloaded.toFloat() / len else if (running) -1f else 0f,
        left = listOfNotNull(
            state.takeIf { waits },
            if (len > 0) stringResource(Res.string.percent, (s.downloaded * 100 / len).coerceIn(0, 100)) else null,
            part.takeIf { connected },
            source,
        ).joinToString(" · "),
        right = when {
            t.state == ThreadState.DONE && len > 0 -> Format.bytes(len)
            s.downloaded > 0 -> Format.bytes(s.downloaded) + (if (len > 0) " / " + Format.bytes(len) else "")
            else -> null
        },
        valueColor = color, leftColor = if (waits) color else colors.onSurfaceVariant,
    )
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
    Card(shape = MaterialTheme.shapes.large, colors = CardDefaults.cardColors(containerColor = if (retrying) colors.tertiaryContainer else colors.errorContainer)) {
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
