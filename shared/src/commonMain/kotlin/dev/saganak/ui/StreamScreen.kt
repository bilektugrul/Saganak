package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.Dp
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.material3.OutlinedCard
import dev.saganak.engine.StreamSourceInfo
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.StreamTrackView
import dev.saganak.data.DownloadStatus
import dev.saganak.engine.Format
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSegmentStatus
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.stringResource

private enum class SegmentFilter { ALL, DOWNLOADED, WAITING, FAILED }


@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun StreamScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    val running = item?.status?.isRunning == true || item?.status?.isPending == true
    var tracks by remember { mutableStateOf<List<StreamTrackView>?>(null) }
    var loaded by remember { mutableStateOf(false) }
    LaunchedEffect(id, running) {
        while (true) {
            tracks = vm.streamSegments(id) ?: tracks
            loaded = true
            delay(if (running) 1_000 else 4_000)
        }
    }
    var trackIndex by remember { mutableIntStateOf(0) }
    var filter by remember { mutableStateOf(SegmentFilter.ALL) }
    var confirmMerge by remember { mutableStateOf(false) }
    val segmentList = rememberLazyListState()
    val scope = rememberCoroutineScope()
    LaunchedEffect(filter, trackIndex) { segmentList.scrollToItem(0) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.stream_title)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back))
                    }
                },
            )
        },
    ) { padding ->
        val list = tracks
        if (item == null || list == null) {
            Box(Modifier.padding(padding).fillMaxSize(), contentAlignment = Alignment.Center) {
                if (item != null && !loaded) CircularProgressIndicator()
                else Text(
                    stringResource(if (item == null) Res.string.detail_missing else Res.string.stream_unavailable),
                    Modifier.padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            return@Scaffold
        }
        val track = list[trackIndex.coerceIn(0, list.lastIndex)]
        val segments = track.segments
        val failed = list.sumOf { t -> t.segments.count { it.status == StreamSegmentStatus.FAILED } }
        val shown = when (filter) {
            SegmentFilter.ALL -> segments
            SegmentFilter.DOWNLOADED -> segments.filter { it.downloaded }
            SegmentFilter.WAITING -> segments.filter { it.waiting }
            SegmentFilter.FAILED -> segments.filter { it.failedOrSkipped }
        }
        BoxWithConstraints(Modifier.padding(padding).fillMaxSize()) {
        val pageHeight = maxHeight
        var headerHeight by remember { mutableStateOf(0.dp) }
        val density = LocalDensity.current
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
          Column(
            Modifier.onSizeChanged { headerHeight = with(density) { it.height.toDp() } },
            verticalArrangement = Arrangement.spacedBy(12.dp),
          ) {
            if (item.status == DownloadStatus.REVIEW && failed > 0) {
                ReviewCard(failed, onRetry = { vm.resume(listOf(id)) }, onMerge = { confirmMerge = true })
            } else if (running && failed > 0) {
                Note(stringResource(Res.string.stream_running_note, failed))
            }
            if (list.size > 1) {
                SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
                    list.forEachIndexed { i, t ->
                        SegmentedButton(
                            selected = i == trackIndex,
                            onClick = { trackIndex = i },
                            shape = SegmentedButtonDefaults.itemShape(i, list.size),
                        ) { Text(trackLabel(t, i), maxLines = 1) }
                    }
                }
            }
            SummaryCard(segments) { index ->
                filter = SegmentFilter.ALL
                scope.launch { segmentList.scrollToItem(index) }
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(filter == SegmentFilter.ALL, { filter = SegmentFilter.ALL }, { Text(stringResource(Res.string.stream_filter_all) + " · ${segments.size}") })
                FilterChip(filter == SegmentFilter.DOWNLOADED, { filter = SegmentFilter.DOWNLOADED }, { Text(stringResource(Res.string.stream_filter_downloaded) + " · ${segments.count { it.downloaded }}") })
                FilterChip(filter == SegmentFilter.WAITING, { filter = SegmentFilter.WAITING }, { Text(stringResource(Res.string.stream_filter_waiting) + " · ${segments.count { it.waiting }}") })
                FilterChip(filter == SegmentFilter.FAILED, { filter = SegmentFilter.FAILED }, { Text(stringResource(Res.string.stream_filter_failed) + " · ${segments.count { it.failedOrSkipped }}") })
            }
          }
            val below = pageHeight - headerHeight - 8.dp - 12.dp - 16.dp
            SegmentsCard(shown, segmentList, if (below >= SEGMENT_ROW_HEIGHT * 4) below else pageHeight - 24.dp, canRetry = !running) { s -> vm.retryStreamSegments(id, trackIndex, setOf(s.index)) }
        }
        }
        if (confirmMerge) {
            val seconds = list.sumOf { t -> t.segments.filter { it.status == StreamSegmentStatus.FAILED }.sumOf { it.duration } }
            AlertDialog(
                onDismissRequest = { confirmMerge = false },
                title = { Text(stringResource(Res.string.stream_merge_confirm_title)) },
                text = { Text(stringResource(Res.string.stream_merge_confirm_text, failed, clock(seconds))) },
                confirmButton = {
                    TextButton(onClick = { vm.mergeStream(id); confirmMerge = false }) { Text(stringResource(Res.string.stream_merge)) }
                },
                dismissButton = { TextButton(onClick = { confirmMerge = false }) { Text(stringResource(Res.string.action_cancel)) } },
            )
        }
    }
}

/**
 * The segment list in a card as tall as the window allows ([maxHeight]) but no taller than its rows, scrolled inside with its
 * own scrollbar. Scrolling the page brings the whole card into view.
 */
@Composable
private fun SegmentsCard(
    shown: List<StreamSegmentInfo>, state: LazyListState, maxHeight: Dp, canRetry: Boolean, onRetry: (StreamSegmentInfo) -> Unit,
) {
    OutlinedCard(Modifier.fillMaxWidth()) {
        if (shown.isEmpty()) {
            Text(
                stringResource(Res.string.stream_filter_empty), Modifier.fillMaxWidth().padding(24.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium,
            )
            return@OutlinedCard
        }
        val content = SEGMENT_ROW_HEIGHT * shown.size + SEGMENT_SPACING * (shown.size - 1) + 16.dp
        val minimum = SEGMENT_ROW_HEIGHT * 3 + SEGMENT_SPACING * 2 + 16.dp
        Row(Modifier.fillMaxWidth().height(minOf(content, maxOf(maxHeight, minimum)))) {
            LazyColumn(
                Modifier.weight(1f).fillMaxHeight(),
                state = state,
                contentPadding = PaddingValues(start = 8.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                verticalArrangement = Arrangement.spacedBy(SEGMENT_SPACING),
            ) {
                items(shown, key = { it.index }) { s -> SegmentRow(s, canRetry) { onRetry(s) } }
            }
            ListScrollbar(state, Modifier.fillMaxHeight().padding(top = 8.dp, bottom = 8.dp, end = 4.dp))
        }
    }
}

private val SEGMENT_ROW_HEIGHT = 56.dp
private val SEGMENT_SPACING = 6.dp

/** The servers a stream's segments come from, with what each delivered and its limits. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SourcesScreen(vm: MainViewModel, id: Long, onBack: () -> Unit) {
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.firstOrNull { it.id == id }
    val running = item?.status?.isRunning == true || item?.status?.isPending == true
    var tracks by remember { mutableStateOf<List<StreamTrackView>?>(null) }
    var loaded by remember { mutableStateOf(false) }
    LaunchedEffect(id, running) {
        while (true) {
            tracks = vm.streamSegments(id) ?: tracks
            loaded = true
            delay(if (running) 1_000 else 4_000)
        }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.stream_sources)) },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) }
                },
            )
        },
    ) { padding ->
        val list = tracks
        if (item == null || list == null || list.all { it.sources.isEmpty() }) {
            Box(Modifier.padding(padding).fillMaxSize(), contentAlignment = Alignment.Center) {
                if (item != null && !loaded) CircularProgressIndicator()
                else Text(
                    stringResource(if (item == null) Res.string.detail_missing else Res.string.stream_sources_unavailable),
                    Modifier.padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            return@Scaffold
        }
        SourcesContent(list, Modifier.padding(padding))
    }
}

/** Every server the stream's segments come from, merged over all tracks. */
@Composable
private fun SourcesContent(tracks: List<StreamTrackView>, modifier: Modifier) {
    val sources = tracks.flatMap { it.sources }.groupBy { it.host }.map { (host, list) ->
        StreamSourceInfo(
            host, list.sumOf { it.segments }, list.sumOf { it.bytes }, list.sumOf { it.active }, list.sumOf { it.refused },
            list.sumOf { it.errors }, list.firstNotNullOfOrNull { it.lastError }, list.maxOf { it.waitingMs },
            list.minOf { it.limit }, list.maxOf { it.intervalMs },
        )
    }.sortedWith(compareByDescending<StreamSourceInfo> { it.segments }.thenBy { it.host })
    Column(
        modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Note(stringResource(Res.string.stream_sources_note, sources.size))
        sources.forEach { SourceCard(it) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SourceCard(s: StreamSourceInfo) {
    val colors = MaterialTheme.colorScheme
    val banned = s.waitingMs > 0
    Card(colors = CardDefaults.cardColors(containerColor = if (banned) colors.errorContainer.copy(alpha = 0.45f) else colors.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(10.dp).clip(CircleShape).background(if (banned) colors.error else if (s.active > 0) colors.tertiary else colors.primary))
                Spacer(Modifier.width(10.dp))
                Text(s.host, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium, fontFamily = FontFamily.Monospace, maxLines = 1)
            }
            Text(
                when {
                    banned -> stringResource(Res.string.stream_source_banned, clock(s.waitingMs / 1000.0))
                    s.active > 0 -> stringResource(Res.string.stream_source_active, s.active)
                    else -> stringResource(Res.string.stream_source_idle)
                },
                style = MaterialTheme.typography.bodyMedium, color = if (banned) colors.error else colors.onSurfaceVariant,
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Legend(colors.primary, stringResource(Res.string.stream_source_segments), s.segments)
                if (s.bytes > 0) Text(Format.bytes(s.bytes), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                if (s.refused > 0) Legend(colors.error, stringResource(Res.string.stream_source_refused), s.refused)
                if (s.errors > 0) Legend(colors.error, stringResource(Res.string.stream_source_errors), s.errors)
            }
            Text(
                if (s.intervalMs > 0) stringResource(Res.string.stream_source_limit_interval, s.limit, "%.1f".format(s.intervalMs / 1000.0))
                else stringResource(Res.string.stream_source_limit, s.limit),
                style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant,
            )
            s.lastError?.let {
                Text(stringResource(Res.string.stream_source_last_error, it), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant, maxLines = 2)
            }
        }
    }
}

private val StreamSegmentInfo.downloaded get() = status == StreamSegmentStatus.DONE || status == StreamSegmentStatus.MERGED
private val StreamSegmentInfo.failedOrSkipped get() = status == StreamSegmentStatus.FAILED || status == StreamSegmentStatus.SKIPPED
private val StreamSegmentInfo.waiting get() = status == StreamSegmentStatus.PENDING || status == StreamSegmentStatus.DOWNLOADING

@Composable
private fun trackLabel(t: StreamTrackView, index: Int): String = when {
    !t.audio -> stringResource(Res.string.stream_video)
    else -> t.name ?: t.language ?: stringResource(Res.string.stream_audio, index)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ReviewCard(failed: Int, onRetry: () -> Unit, onMerge: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.errorContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.ErrorOutline, null, tint = colors.onErrorContainer)
                Spacer(Modifier.width(10.dp))
                Text(
                    stringResource(Res.string.stream_review_title, failed),
                    style = MaterialTheme.typography.titleMedium, color = colors.onErrorContainer,
                )
            }
            Text(stringResource(Res.string.stream_review_text), style = MaterialTheme.typography.bodyMedium, color = colors.onErrorContainer)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = onRetry) {
                    Icon(Icons.Default.Refresh, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.stream_retry_failed))
                }
                Button(onClick = onMerge, colors = ButtonDefaults.buttonColors(containerColor = colors.error, contentColor = colors.onError)) {
                    Icon(Icons.Default.Check, null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(stringResource(Res.string.stream_merge))
                }
            }
        }
    }
}

@Composable
private fun Note(text: String) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
        Text(text, Modifier.padding(16.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSecondaryContainer)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SummaryCard(segments: List<StreamSegmentInfo>, onPick: (Int) -> Unit) {
    val colors = MaterialTheme.colorScheme
    val done = segments.count { it.status == StreamSegmentStatus.DONE || it.status == StreamSegmentStatus.MERGED }
    val failed = segments.count { it.status == StreamSegmentStatus.FAILED }
    val skipped = segments.count { it.status == StreamSegmentStatus.SKIPPED }
    val waiting = segments.size - done - failed - skipped
    val bytes = segments.sumOf { it.bytes }
    val duration = segments.sumOf { it.duration }
    Card(colors = CardDefaults.cardColors(containerColor = colors.surfaceContainerLow)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.Bottom) {
                Text("$done", style = MaterialTheme.typography.displaySmall, color = colors.primary)
                Text(" / ${segments.size}", style = MaterialTheme.typography.titleLarge, color = colors.onSurfaceVariant)
                Spacer(Modifier.weight(1f))
                Column(horizontalAlignment = Alignment.End) {
                    Text(clock(duration), style = MaterialTheme.typography.titleMedium)
                    if (bytes > 0) Text(Format.bytes(bytes), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                }
            }
            Timeline(segments, Modifier.fillMaxWidth().height(22.dp), onPick)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Legend(statusColor(StreamSegmentStatus.MERGED), stringResource(Res.string.stream_count_done), done)
                if (waiting > 0) Legend(statusColor(StreamSegmentStatus.PENDING), stringResource(Res.string.stream_count_pending), waiting)
                if (failed > 0) Legend(statusColor(StreamSegmentStatus.FAILED), stringResource(Res.string.stream_count_failed), failed)
                if (skipped > 0) Legend(statusColor(StreamSegmentStatus.SKIPPED), stringResource(Res.string.stream_count_skipped), skipped)
            }
        }
    }
}

@Composable
private fun Legend(color: Color, label: String, count: Int) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(10.dp).clip(CircleShape).background(color))
        Spacer(Modifier.width(6.dp))
        Text("$label ", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text("$count", style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.SemiBold)
    }
}

/** The video's timeline: each segment takes space proportional to its duration; the tapped segment is shown in the list. */
@Composable
private fun Timeline(segments: List<StreamSegmentInfo>, modifier: Modifier, onPick: (Int) -> Unit) {
    val colors = segments.map { statusColor(it.status) }
    val track = MaterialTheme.colorScheme.surfaceContainerHighest
    val total = segments.sumOf { it.duration }.takeIf { it > 0 } ?: segments.size.toDouble()
    fun width(s: StreamSegmentInfo) = if (segments.sumOf { it.duration } > 0) s.duration else 1.0
    Canvas(
        modifier.pointerInput(segments.size) {
            detectTapGestures { p ->
                val at = p.x / size.width * total
                var acc = 0.0
                val hit = segments.indexOfFirst { s -> acc += width(s); acc >= at }
                if (hit >= 0) onPick(hit)
            }
        }
    ) {
        val w = size.width
        val h = size.height
        val r = CornerRadius(h / 2, h / 2)
        clipPath(Path().apply { addRoundRect(RoundRect(0f, 0f, w, h, r)) }) {
            drawRect(track)
            var x = 0.0
            segments.forEachIndexed { i, s ->
                val x0 = (x / total * w).toFloat()
                x += width(s)
                val x1 = (x / total * w).toFloat()
                if (s.status != StreamSegmentStatus.PENDING) {
                    // Failed ones are drawn at least 2 dp wide so very short segments show too.
                    val min = if (s.status == StreamSegmentStatus.FAILED) 2.dp.toPx() else 0f
                    drawRect(colors[i], Offset(x0, 0f), Size(maxOf(x1 - x0, min), h))
                }
            }
        }
    }
}

@Composable
private fun statusColor(status: StreamSegmentStatus): Color {
    val c = MaterialTheme.colorScheme
    return when (status) {
        StreamSegmentStatus.DONE, StreamSegmentStatus.MERGED -> c.primary
        StreamSegmentStatus.DOWNLOADING -> c.tertiary
        StreamSegmentStatus.PENDING -> c.surfaceContainerHighest
        StreamSegmentStatus.FAILED -> c.error
        StreamSegmentStatus.SKIPPED -> c.outline
    }
}

@Composable
private fun SegmentRow(s: StreamSegmentInfo, canRetry: Boolean, onRetry: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val failed = s.status == StreamSegmentStatus.FAILED
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp))
            .background(if (failed) colors.errorContainer.copy(alpha = 0.45f) else colors.surfaceContainerLow)
            .padding(start = 12.dp, end = 4.dp, top = 6.dp, bottom = 6.dp)
            .height(44.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(8.dp).clip(CircleShape).background(statusColor(s.status)))
        Spacer(Modifier.width(12.dp))
        Text(
            "#${s.index + 1}", Modifier.widthIn(min = 52.dp),
            style = MaterialTheme.typography.labelLarge, fontFamily = FontFamily.Monospace, color = colors.onSurfaceVariant,
        )
        Column(Modifier.weight(1f)) {
            Text("${clock(s.start)} – ${clock(s.start + s.duration)}", style = MaterialTheme.typography.bodyMedium)
            Text(
                listOfNotNull(statusText(s), s.source).joinToString(" · "), style = MaterialTheme.typography.bodySmall,
                color = if (failed) colors.error else colors.onSurfaceVariant, maxLines = 1,
            )
        }
        if (s.bytes > 0) {
            Text(Format.bytes(s.bytes), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            Spacer(Modifier.width(12.dp))
        }
        if (failed) {
            IconButton(onClick = onRetry, enabled = canRetry) {
                Icon(Icons.Default.Refresh, stringResource(Res.string.stream_retry_one), tint = if (canRetry) colors.error else colors.onSurfaceVariant)
            }
        } else {
            Spacer(Modifier.width(8.dp))
        }
    }
}

@Composable
private fun statusText(s: StreamSegmentInfo): String = when (s.status) {
    StreamSegmentStatus.PENDING -> stringResource(Res.string.stream_status_pending)
    StreamSegmentStatus.DOWNLOADING -> stringResource(Res.string.stream_status_downloading)
    StreamSegmentStatus.DONE -> stringResource(Res.string.stream_status_done)
    StreamSegmentStatus.MERGED -> stringResource(Res.string.stream_status_merged)
    StreamSegmentStatus.FAILED -> stringResource(Res.string.stream_status_failed, s.error ?: "?")
    StreamSegmentStatus.SKIPPED -> stringResource(Res.string.stream_status_skipped)
}

/** Writes seconds as "1:02:05" or "22:59". */
private fun clock(seconds: Double): String {
    val t = seconds.toLong()
    val h = t / 3600
    val m = t % 3600 / 60
    val s = t % 60
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}
