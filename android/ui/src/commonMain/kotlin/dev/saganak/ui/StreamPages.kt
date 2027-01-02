package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.core.StreamTrackView
import dev.saganak.engine.Format
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSegmentStatus
import dev.saganak.engine.StreamSourceInfo
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

private enum class SegmentFilter { ALL, DOWNLOADED, WAITING, FAILED }

/** A stream's parts as they were last read. */
@Stable
internal class StreamParts {
    var tracks by mutableStateOf<List<StreamTrackView>?>(null)
    var loaded by mutableStateOf(false)

    val all: List<StreamSegmentInfo> get() = tracks.orEmpty().flatMap { it.segments }
    val failed: List<StreamSegmentInfo> get() = all.filter { it.status == StreamSegmentStatus.FAILED }
}

/** The parts of the stream [id], read again and again while the open tab shows them. */
@Composable
internal fun rememberStreamParts(vm: MainViewModel, id: Long, running: Boolean, shown: Boolean): StreamParts {
    val parts = remember(id) { StreamParts() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(id, running, shown, lifecycle) {
        if (!shown) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                parts.tracks = vm.streamSegments(id) ?: parts.tracks
                parts.loaded = true
                delay(if (running) 1_000 else 4_000)
            }
        }
    }
    return parts
}

@Composable
private fun Unavailable(text: StringResource) = Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
    Text(stringResource(text), Modifier.padding(24.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** Every part of a stream: the track's timeline, what became of the parts, and the parts one by one. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StreamPage(vm: MainViewModel, id: Long, running: Boolean, parts: StreamParts, side: Dp) {
    var trackIndex by rememberSaveable { mutableIntStateOf(0) }
    var filter by rememberSaveable { mutableStateOf(SegmentFilter.ALL) }
    val segmentList = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val list = parts.tracks?.takeIf { it.isNotEmpty() }
    if (list == null) return if (parts.loaded) Unavailable(Res.string.stream_unavailable) else Loading()

    fun pick(by: SegmentFilter) {
        filter = by
        scope.launch { segmentList.scrollToItem(0) }
    }
    val open = trackIndex.coerceIn(0, list.lastIndex)
    val segments = list[open].segments
    val failed = parts.failed.size
    val counts = SegmentFilter.entries.associateWith { by -> segments.count { it.fits(by) } }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val pageHeight = maxHeight
        var headerHeight by remember { mutableStateOf(0.dp) }
        val density = LocalDensity.current
        TabColumn(side) {
            DetailCard {
                Column(Modifier.onSizeChanged { headerHeight = with(density) { it.height.toDp() } }, Arrangement.spacedBy(12.dp)) {
                    CardTitle(
                        stringResource(Res.string.stream_tab),
                        stringResource(Res.string.parts_done_of, counts.getValue(SegmentFilter.DOWNLOADED), segments.size),
                    )
                    if (running && failed > 0) Text(
                        stringResource(Res.string.stream_running_note, failed),
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.tertiary,
                    )
                    if (list.size > 1) FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        list.forEachIndexed { i, t ->
                            FilterChip(
                                i == open,
                                { trackIndex = i; scope.launch { segmentList.scrollToItem(0) } },
                                { Text(trackLabel(t, i)) },
                            )
                        }
                    }
                    Summary(segments) { index ->
                        filter = SegmentFilter.ALL
                        scope.launch { segmentList.scrollToItem(index) }
                    }
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        SegmentFilter.entries.forEach { by ->
                            FilterChip(filter == by, { pick(by) }, { Text(stringResource(by.title) + " · ${counts.getValue(by)}") })
                        }
                    }
                }
                Segments(
                    segments.filter { it.fits(filter) }, segmentList, pageHeight - headerHeight - 64.dp, canRetry = !running,
                ) { s -> vm.retryStreamSegments(id, open, setOf(s.index)) }
            }
        }
    }
}

private val SegmentFilter.title get() = when (this) {
    SegmentFilter.ALL -> Res.string.stream_filter_all
    SegmentFilter.DOWNLOADED -> Res.string.stream_filter_downloaded
    SegmentFilter.WAITING -> Res.string.stream_filter_waiting
    SegmentFilter.FAILED -> Res.string.stream_filter_failed
}

private fun StreamSegmentInfo.fits(filter: SegmentFilter) = when (filter) {
    SegmentFilter.ALL -> true
    SegmentFilter.DOWNLOADED -> status == StreamSegmentStatus.DONE || status == StreamSegmentStatus.MERGED
    SegmentFilter.WAITING -> status == StreamSegmentStatus.PENDING || status == StreamSegmentStatus.DOWNLOADING
    SegmentFilter.FAILED -> status == StreamSegmentStatus.FAILED || status == StreamSegmentStatus.SKIPPED
}

/** Says what is left out before a stream is merged without the parts that failed. */
@Composable
internal fun MergeDialog(failed: List<StreamSegmentInfo>, onConfirm: () -> Unit, onDismiss: () -> Unit) = AlertDialog(
    onDismissRequest = onDismiss,
    title = { Text(stringResource(Res.string.stream_merge_confirm_title)) },
    text = { Text(stringResource(Res.string.stream_merge_confirm_text, failed.size, clock(failed.sumOf { it.duration }))) },
    confirmButton = { TextButton(onClick = onConfirm) { Text(stringResource(Res.string.stream_merge)) } },
    dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
)

/**
 * The segments in the window's space below the header ([maxHeight]) but no taller than their rows, scrolled inside with
 * their own scrollbar. Only a window too short for two rows makes the page scroll.
 */
@Composable
private fun Segments(
    shown: List<StreamSegmentInfo>, state: LazyListState, maxHeight: Dp, canRetry: Boolean, onRetry: (StreamSegmentInfo) -> Unit,
) {
    if (shown.isEmpty()) {
        Text(
            stringResource(Res.string.stream_filter_empty), Modifier.fillMaxWidth().padding(vertical = 24.dp),
            color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyMedium,
        )
        return
    }
    val row = SEGMENT_ROW_HEIGHT * LocalDensity.current.fontScale.coerceAtLeast(1f)
    Row(Modifier.fillMaxWidth().padding(top = 8.dp).height(minOf(row * shown.size, maxOf(maxHeight, row * 2)))) {
        LazyColumn(Modifier.weight(1f).fillMaxHeight(), state = state) {
            items(shown, key = { it.index }) { s -> SegmentRow(s, row, canRetry) { onRetry(s) } }
        }
        ListScrollbar(state, Modifier.fillMaxHeight().padding(start = 4.dp))
    }
}

private val SEGMENT_ROW_HEIGHT = 56.dp

/** The servers the stream's segments come from, merged over all tracks, with what each delivered and its limits. */
@Composable
internal fun StreamSourcesPage(parts: StreamParts, side: Dp) {
    val sources = parts.tracks.orEmpty().flatMap { it.sources }.groupBy { it.host }.map { (host, list) ->
        StreamSourceInfo(
            host, list.sumOf { it.segments }, list.sumOf { it.bytes }, list.sumOf { it.active }, list.sumOf { it.refused },
            list.sumOf { it.errors }, list.firstNotNullOfOrNull { it.lastError }, list.maxOf { it.waitingMs },
            list.minOf { it.limit }, list.maxOf { it.intervalMs },
        )
    }.sortedWith(compareByDescending<StreamSourceInfo> { it.segments }.thenBy { it.host })
    if (sources.isEmpty()) return if (parts.loaded) Unavailable(Res.string.stream_sources_unavailable) else Loading()
    TabColumn(side) {
        DetailCard {
            CardTitle(stringResource(Res.string.parts_sources), pluralStringResource(Res.plurals.sources_count, sources.size, sources.size))
            Text(
                stringResource(Res.string.stream_sources_note, sources.size), Modifier.padding(vertical = 4.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            sources.forEachIndexed { i, s ->
                if (i > 0) RowDivider()
                StreamSourceRow(s)
            }
        }
    }
}

@Composable
private fun StreamSourceRow(s: StreamSourceInfo) {
    val colors = MaterialTheme.colorScheme
    val banned = s.waitingMs > 0
    val small = MaterialTheme.typography.bodySmall
    Column(Modifier.padding(bottom = 10.dp), Arrangement.spacedBy(2.dp)) {
        PartRow(
            s.host, if (s.bytes > 0) Format.bytes(s.bytes) else "",
            left = when {
                banned -> stringResource(Res.string.stream_source_banned, clock(s.waitingMs / 1000.0))
                s.active > 0 -> stringResource(Res.string.stream_source_active, s.active)
                else -> stringResource(Res.string.stream_source_idle)
            },
            leftColor = if (banned) colors.error else if (s.active > 0) colors.primary else colors.onSurfaceVariant,
        )
        Text(
            listOfNotNull(
                stringResource(Res.string.stream_source_segments) + " " + s.segments,
                if (s.refused > 0) stringResource(Res.string.stream_source_refused) + " " + s.refused else null,
                if (s.errors > 0) stringResource(Res.string.stream_source_errors) + " " + s.errors else null,
            ).joinToString(" · "),
            style = small, color = colors.onSurfaceVariant,
        )
        Text(
            if (s.intervalMs > 0) stringResource(Res.string.stream_source_limit_interval, s.limit, "%.1f".format(s.intervalMs / 1000.0))
            else stringResource(Res.string.stream_source_limit, s.limit),
            style = small, color = colors.onSurfaceVariant,
        )
        s.lastError?.let { Text(stringResource(Res.string.stream_source_last_error, it), style = small, color = colors.onSurfaceVariant, maxLines = 2) }
    }
}

@Composable
private fun trackLabel(t: StreamTrackView, index: Int): String = when {
    !t.audio -> stringResource(Res.string.stream_video)
    else -> t.name ?: t.language ?: stringResource(Res.string.stream_audio, index)
}

/** The track's length and size, its timeline and how many parts are in which state. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Summary(segments: List<StreamSegmentInfo>, onPick: (Int) -> Unit) {
    val done = segments.count { it.status == StreamSegmentStatus.DONE || it.status == StreamSegmentStatus.MERGED }
    val failed = segments.count { it.status == StreamSegmentStatus.FAILED }
    val skipped = segments.count { it.status == StreamSegmentStatus.SKIPPED }
    val waiting = segments.size - done - failed - skipped
    val bytes = segments.sumOf { it.bytes }
    Text(
        listOfNotNull(clock(segments.sumOf { it.duration }), if (bytes > 0) Format.bytes(bytes) else null).joinToString(" · "),
        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Timeline(segments, Modifier.fillMaxWidth().height(22.dp), onPick)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Legend(statusColor(StreamSegmentStatus.MERGED), stringResource(Res.string.stream_count_done), done)
        if (waiting > 0) Legend(statusColor(StreamSegmentStatus.PENDING), stringResource(Res.string.stream_count_pending), waiting)
        if (failed > 0) Legend(statusColor(StreamSegmentStatus.FAILED), stringResource(Res.string.stream_count_failed), failed)
        if (skipped > 0) Legend(statusColor(StreamSegmentStatus.SKIPPED), stringResource(Res.string.stream_count_skipped), skipped)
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
    val track = statusColor(StreamSegmentStatus.PENDING)
    val length = segments.sumOf { it.duration }
    val total = if (length > 0) length else segments.size.toDouble()
    fun width(s: StreamSegmentInfo) = if (length > 0) s.duration else 1.0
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
        StreamSegmentStatus.PENDING -> missingColor()
        StreamSegmentStatus.FAILED -> c.error
        StreamSegmentStatus.SKIPPED -> c.outline
    }
}

@Composable
private fun SegmentRow(s: StreamSegmentInfo, height: Dp, canRetry: Boolean, onRetry: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val failed = s.status == StreamSegmentStatus.FAILED
    Column(Modifier.height(height)) {
        RowDivider()
        Row(Modifier.fillMaxWidth().weight(1f), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(
                    "#${s.index + 1} · ${clock(s.start)} – ${clock(s.start + s.duration)}",
                    style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Text(
                    listOfNotNull(statusText(s), s.source).joinToString(" · "), style = MaterialTheme.typography.bodySmall,
                    color = if (failed) colors.error else colors.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
            if (s.bytes > 0) Text(Format.bytes(s.bytes), Modifier.padding(start = 10.dp), style = MaterialTheme.typography.bodyMedium)
            if (failed) TextButton(onRetry, enabled = canRetry, colors = ButtonDefaults.textButtonColors(contentColor = colors.error)) {
                Text(stringResource(Res.string.stream_retry_one))
            }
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
