package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.State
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleStartEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.CoreInterface
import dev.saganak.core.ffi.FfiPeer
import dev.saganak.core.ffi.FfiPieces
import dev.saganak.core.ffi.FfiShareLimits
import dev.saganak.core.ffi.FfiSharing
import dev.saganak.core.ffi.FfiTorrentCallException
import dev.saganak.core.ffi.FfiTorrentFileRow
import dev.saganak.core.ffi.FfiTorrentGeneral
import dev.saganak.core.ffi.FfiTorrentOrigin
import dev.saganak.core.ffi.FfiTracker
import dev.saganak.data.DownloadItem
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/** [watch]: the figures the core has to be asked to keep coming while the tab is open. */
internal enum class TorrentTab(val title: StringResource, val watch: String?) {
    STATUS(Res.string.torrent_tab_status, "PIECES"),
    INFO(Res.string.torrent_tab_info, null),
    FILES(Res.string.torrent_tab_files, "FILES"),
    TRACKERS(Res.string.torrent_tab_trackers, "TRACKERS"),
    PEERS(Res.string.torrent_tab_peers, null),
    PIECES(Res.string.torrent_tab_pieces, "PIECES"),
    SHARING(Res.string.torrent_tab_sharing, null),
}

private const val REFRESH_MS = 2_000L
private const val STATUS_REFRESH_MS = 1_000L
private const val TRACKER_REFRESH_MS = 10_000L

/** How full each of the map's [cells] is, 0 to 1, and in which of them a piece is on its way. */
internal data class PieceGrid(val done: Int, val total: Int, val cells: List<Float>, val arriving: Set<Int>)

/** What the tabs show; kept while another tab is open. */
@Stable
internal class TorrentDetails {
    var loaded by mutableStateOf(emptySet<TorrentTab>())
    var files by mutableStateOf(emptyList<FfiTorrentFileRow>())
    var have by mutableStateOf(emptyList<ULong>())
    var trackers by mutableStateOf(emptyList<FfiTracker>())
    var peers by mutableStateOf(emptyList<FfiPeer>())
    var pieces by mutableStateOf<PieceGrid?>(null)
    var sharing by mutableStateOf<FfiSharing?>(null)
    var general by mutableStateOf<FfiTorrentGeneral?>(null)
    /** The pieces of [general] as one line. */
    var bar by mutableStateOf<PieceGrid?>(null)
    var origin by mutableStateOf<FfiTorrentOrigin?>(null)

    /** Raised after a change by the user, to read again at once. */
    var changes by mutableIntStateOf(0)
}

/** Reads [tab] while the app is on screen: again and again while the torrent runs, otherwise once. */
@Composable
internal fun LoadDetails(torrents: CoreInterface, item: DownloadItem, tab: TorrentTab, details: TorrentDetails) {
    val id = item.id
    val running = item.status.isRunning || item.status.isSeeding
    LifecycleStartEffect(id, tab.watch) {
        val watching = tab.watch?.let { torrents.subscribeTorrent(id, it) }
        onStopOrDispose {
            watching?.end()
            watching?.close()
        }
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(id, tab, item.status, item.torrent?.pieces, details.changes, lifecycle) {
        suspend fun <T> io(read: () -> T): T = withContext(Dispatchers.IO) { read() }
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (tab == TorrentTab.FILES) {
                details.files = io { runCatching { torrents.torrentFiles(id) }.getOrDefault(emptyList()) }
            }
            if (tab == TorrentTab.INFO && details.origin == null) details.origin = io { torrents.torrentOrigin(id) }
            var ordered = false
            do {
                when (tab) {
                    TorrentTab.FILES -> {
                        val have = io { torrents.torrentFileProgress(id) }
                        if (have.isNotEmpty()) details.have = have
                    }
                    TorrentTab.TRACKERS -> details.trackers = io { torrents.torrentTrackers(id) }
                    TorrentTab.PEERS -> {
                        val now = io { torrents.torrentPeers(id) }
                        details.peers = if (ordered) steadyOrder(details.peers, now) else now
                        // The first answer has no speeds to sort by yet.
                        ordered = ordered || now.any { it.downBps + it.upBps > 0uL }
                    }
                    TorrentTab.PIECES -> details.pieces = io { torrents.torrentPieces(id)?.let { pieceGrid(it, PIECE_COLUMNS * PIECE_ROWS) } }
                    TorrentTab.SHARING -> details.sharing = io { torrents.torrentSharing(id) }
                    TorrentTab.STATUS, TorrentTab.INFO -> {
                        details.sharing = io { torrents.torrentSharing(id) }
                        val (general, bar) = io {
                            val now = torrents.torrentGeneral(id)
                            now to now?.pieces?.let { pieceGrid(it, BAR_CELLS) }
                        }
                        details.general = general
                        details.bar = bar
                    }
                }
                details.loaded += tab
                if (running) {
                    delay(
                        when (tab) {
                            TorrentTab.STATUS -> STATUS_REFRESH_MS
                            TorrentTab.TRACKERS -> TRACKER_REFRESH_MS
                            else -> REFRESH_MS
                        },
                    )
                }
            } while (running)
        }
    }
}

/** [now] in the order already shown, newcomers last, so that rows don't move under the finger. */
internal fun steadyOrder(shown: List<FfiPeer>, now: List<FfiPeer>): List<FfiPeer> {
    val place = shown.withIndex().associate { (i, p) -> p.addr to i }
    return now.sortedBy { place[it.addr] ?: Int.MAX_VALUE }
}

/** What [read] gives, read again every two seconds while the screen is visible. [again] reads it at once. */
@Composable
internal fun <T> refreshed(initial: T, vararg keys: Any?, read: suspend () -> T): State<T> {
    val state = remember(*keys) { mutableStateOf(initial) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(*keys, lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                state.value = withContext(Dispatchers.IO) { read() }
                delay(REFRESH_MS)
            }
        }
    }
    return state
}

/** The space around a page's content: on wide screens it stays in the middle. */
internal fun pagePadding(side: Dp) = PaddingValues(start = side, end = side, top = 8.dp, bottom = 24.dp)

@Composable
private fun Note(text: StringResource) = Text(
    stringResource(text), Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
)

@Composable
private fun Loading() = Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }

private fun priorityLabel(priority: String) = when (priority) {
    "SKIP" -> Res.string.torrent_priority_skip
    "HIGH" -> Res.string.torrent_priority_high
    "MAXIMUM" -> Res.string.torrent_priority_maximum
    else -> Res.string.torrent_priority_normal
}

@Composable
internal fun FilesPage(vm: MainViewModel, id: Long, details: TorrentDetails, side: Dp, open: Boolean) {
    val torrents = vm.controller.torrents
    val scope = rememberCoroutineScope()
    val rename = rememberRenaming(vm, id) { details.changes++ }
    var search by rememberSaveable { mutableStateOf("") }
    BackHandler(open && search.isNotEmpty()) { search = "" }
    if (TorrentTab.FILES !in details.loaded) return Loading()
    val files = details.files
    val paths = remember(files) { files.map { it.path } }
    val shown = rememberMatching(paths, remember(files) { files.map { it.size } }, search).map { files[it] }

    fun choose(rows: List<FfiTorrentFileRow>, priority: String) {
        scope.launch(Dispatchers.IO) {
            runCatching { torrents.setTorrentPriorities(id, rows.map { it.index }, priority) }
            details.changes++
        }
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pagePadding(side)) {
        if (files.isEmpty()) item { Note(Res.string.torrent_no_file_list) }
        if (files.size > 10) item {
            FileSearchField(search, Modifier.padding(horizontal = 16.dp)) { search = it }
        }
        if (files.size > 1) item {
            Row(Modifier.padding(horizontal = 4.dp)) {
                TextButton(onClick = { choose(shown.filter { it.priority == "SKIP" }, "NORMAL") }) { Text(stringResource(Res.string.torrent_all)) }
                TextButton(onClick = { choose(shown.filter { it.priority != "SKIP" }, "SKIP") }) { Text(stringResource(Res.string.torrent_none)) }
            }
        }
        if (shown.isEmpty() && files.isNotEmpty()) item { Note(Res.string.torrent_no_match) }
        items(shown, key = { it.index.toInt() }) { file -> FileRow(file, details, rename) { choose(listOf(file), it) } }
        if (files.size > 1) item { Note(Res.string.torrent_priority_order) }
    }
}

@Composable
private fun FileRow(file: FfiTorrentFileRow, details: TorrentDetails, onRename: (String) -> Unit, onPriority: (String) -> Unit) {
    var menu by remember { mutableStateOf(false) }
    val size = file.size.toLong()
    val have = details.have.getOrNull(file.index.toInt())?.toLong()
    val got = if (file.done || have != null && have >= size) size else have
    Box {
        Column(
            Modifier.fillMaxWidth().clickable(onClickLabel = stringResource(Res.string.torrent_change_priority)) { menu = true }
                .heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
        ) {
            Text(file.path.substringAfterLast('/'), style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
            val folder = file.path.substringBeforeLast('/', "")
            if (folder.isNotEmpty()) Text(
                folder, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1, overflow = TextOverflow.StartEllipsis,
            )
            if (file.priority != "SKIP") LinearProgressIndicator(
                progress = { if (size > 0) ((got ?: 0L).toFloat() / size).coerceIn(0f, 1f) else 1f },
                modifier = Modifier.fillMaxWidth().height(4.dp),
                drawStopIndicator = {},
            )
            Text(
                (if (got != null) "${Format.bytes(got)} / " else "") + Format.bytes(size) + " · " + stringResource(priorityLabel(file.priority)),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            listOf("MAXIMUM", "HIGH", "NORMAL", "SKIP").forEach { p ->
                DropdownMenuItem(
                    text = { Text(stringResource(priorityLabel(p))) },
                    leadingIcon = { if (file.priority == p) Icon(Icons.Default.Check, null) },
                    onClick = { onPriority(p); menu = false },
                )
            }
            HorizontalDivider()
            DropdownMenuItem(
                text = { Text(stringResource(Res.string.torrent_rename)) },
                leadingIcon = { Icon(Icons.Outlined.Edit, null) },
                onClick = { onRename(file.path); menu = false },
            )
            val folder = file.path.substringBeforeLast('/', "")
            if (folder.isNotEmpty()) DropdownMenuItem(
                text = { Text(stringResource(Res.string.torrent_rename_folder, folder.substringAfterLast('/'))) },
                leadingIcon = { Icon(Icons.Outlined.Folder, null) },
                onClick = { onRename(folder); menu = false },
            )
        }
    }
}

/** [asks]: whether the torrent runs, so that its trackers can be asked. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun TrackersPage(torrents: CoreInterface, id: Long, asks: Boolean, details: TorrentDetails, side: Dp) {
    var editing by rememberSaveable { mutableStateOf(false) }
    if (TorrentTab.TRACKERS !in details.loaded) return Loading()
    val trackers = details.trackers
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pagePadding(side)) {
        item {
            FlowRow(Modifier.padding(horizontal = 4.dp)) {
                TextButton(onClick = { editing = true }) { Text(stringResource(Res.string.torrent_edit_trackers)) }
                if (asks) TextButton(onClick = { torrents.reannounceTorrents(listOf(id)) }) { Text(stringResource(Res.string.torrent_reannounce)) }
            }
        }
        if (trackers.isEmpty()) item { Note(Res.string.torrent_no_trackers) }
        itemsIndexed(trackers) { _, t -> TrackerRow(t) }
    }
    if (editing && LocalPageOnTop.current) LinesDialog(
        title = Res.string.torrent_edit_trackers,
        hint = Res.string.torrent_edit_trackers_hint,
        read = { torrents.trackerText(id) },
        save = { text ->
            try {
                torrents.setTrackers(id, text)
                null
            } catch (e: FfiTorrentCallException) {
                Res.string.torrent_bad_trackers
            }
        },
    ) { editing = false; details.changes++ }
}

@Composable
private fun TrackerRow(t: FfiTracker) {
    Column(Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.Center) {
        Text(t.url, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
        val state = stringResource(
            when (t.state) {
                "WORKING" -> Res.string.torrent_tracker_working
                "FAILED" -> Res.string.torrent_tracker_failed
                "UDP" -> Res.string.torrent_tracker_udp
                "DROPPED" -> Res.string.torrent_tracker_dropped
                else -> Res.string.torrent_tracker_waiting
            }
        )
        val counts = if (t.seeds >= 0 || t.leechers >= 0) {
            stringResource(Res.string.torrent_tracker_counts, t.seeds.coerceAtLeast(0).toInt(), t.leechers.coerceAtLeast(0).toInt())
        } else null
        val heard = if (t.heardAt > 0) stringResource(Res.string.torrent_tracker_heard, formatDate(t.heardAt)) else null
        Text(
            listOfNotNull(state, t.detail, counts, heard).joinToString(" · "),
            style = MaterialTheme.typography.bodySmall,
            color = if (t.state == "FAILED") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Text with one entry per line; [save] gives what is wrong with it, or null once it is saved. */
@Composable
private fun LinesDialog(title: StringResource, hint: StringResource, read: () -> String, save: (String) -> StringResource?, onDone: () -> Unit) {
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf("") }
    var wrong by remember { mutableStateOf<StringResource?>(null) }
    LaunchedEffect(Unit) { text = withContext(Dispatchers.IO) { read() } }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(title)) },
        text = {
            OutlinedTextField(
                text, { text = it; wrong = null }, minLines = 3, maxLines = 10, isError = wrong != null,
                supportingText = { Text(stringResource(wrong ?: hint)) }, modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            TextButton(onClick = {
                scope.launch {
                    wrong = withContext(Dispatchers.IO) { save(text) }
                    if (wrong == null) onDone()
                }
            }) { Text(stringResource(Res.string.action_apply)) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
internal fun PeersPage(torrents: CoreInterface, id: Long, details: TorrentDetails, side: Dp) {
    val scope = rememberCoroutineScope()
    var adding by rememberSaveable { mutableStateOf(false) }
    if (TorrentTab.PEERS !in details.loaded) return Loading()
    val peers = details.peers
    LazyColumn(Modifier.fillMaxSize(), contentPadding = pagePadding(side)) {
        item {
            TextButton(onClick = { adding = true }, Modifier.padding(horizontal = 4.dp)) { Text(stringResource(Res.string.torrent_add_peers)) }
        }
        if (peers.isEmpty()) item { Note(Res.string.torrent_no_peers) }
        items(peers, key = { it.addr }) { peer ->
            PeerRow(peer) {
                scope.launch(Dispatchers.IO) {
                    torrents.banTorrentPeers(listOf(peer.addr))
                    details.changes++
                }
            }
        }
    }
    if (adding && LocalPageOnTop.current) LinesDialog(
        title = Res.string.torrent_add_peers,
        hint = Res.string.torrent_add_peers_hint,
        read = { "" },
        save = { text ->
            val report = runCatching { torrents.addTorrentPeers(id, text.lines()) }.getOrNull()
            if (report != null && report.bad.isEmpty() && report.refused.isEmpty()) null else Res.string.torrent_bad_peers
        },
    ) { adding = false; details.changes++ }
}

/** The emoji of the flag: the two letters as regional indicators. */
private fun flagOf(country: String) = buildString { country.forEach { appendCodePoint(0x1F1E6 + (it - 'A')) } }

@Composable
private fun PeerRow(peer: FfiPeer, onBan: () -> Unit) {
    val platform = LocalPlatformUi.current
    var menu by remember { mutableStateOf(false) }
    Box {
        Column(
            Modifier.fillMaxWidth().clickable(onClickLabel = stringResource(Res.string.action_more)) { menu = true }
                .heightIn(min = 56.dp).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Row {
                if (LocalSettings.current.torrentPeerCountries) Text(
                    peer.country?.let(::flagOf).orEmpty(),
                    Modifier.widthIn(min = with(LocalDensity.current) { 24.sp.toDp() })
                        .clearAndSetSemantics { peer.countryName?.let { contentDescription = it } },
                    style = MaterialTheme.typography.bodyMedium, maxLines = 1,
                )
                Text(listOfNotNull(peer.addr, peer.client).joinToString(" · "), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Text(
                "↓ ${speedText(peer.downBps.toLong())} · ↑ ${speedText(peer.upBps.toLong())} · " +
                    "${Format.bytes(peer.downloaded.toLong())} / ${Format.bytes(peer.uploaded.toLong())}",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DropdownMenu(menu, onDismissRequest = { menu = false }) {
            peer.countryName?.let {
                Text(
                    it, Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            DropdownMenuItem(
                text = { Text(stringResource(Res.string.torrent_copy_address)) },
                onClick = { platform.copy(peer.addr); menu = false },
            )
            DropdownMenuItem(
                text = { Text(stringResource(Res.string.torrent_ban_peer)) },
                onClick = { onBan(); menu = false },
            )
        }
    }
}

private const val PIECE_COLUMNS = 40
private const val PIECE_ROWS = 25
private const val BAR_CELLS = 300

/** How full each of the grid's cells is, 0 to 1; a cell stands for one or more pieces. */
internal fun pieceCells(have: ByteArray, total: Int, cells: Int): List<Float> {
    val count = minOf(total, cells)
    return List(count) { cell ->
        val from = (cell.toLong() * total / count).toInt()
        val to = ((cell + 1L) * total / count).toInt()
        val full = (from until to).count { i -> (have.getOrElse(i / 8) { 0 }.toInt() shr (7 - i % 8)) and 1 == 1 }
        full.toFloat() / (to - from)
    }
}

/** The cells of [pieceCells] that the pieces in [arriving] belong to. */
internal fun arrivingCells(arriving: List<UInt>, total: Int, cells: Int): Set<Int> {
    val count = minOf(total, cells)
    // The cell whose range in pieceCells holds the piece.
    return arriving.filter { it.toLong() < total }.mapTo(mutableSetOf()) { (((it.toLong() + 1) * count - 1) / total).toInt() }
}

private fun pieceGrid(map: FfiPieces, cells: Int): PieceGrid {
    val total = map.total.toInt()
    return PieceGrid(
        map.have.sumOf { (it.toInt() and 0xff).countOneBits() }, total,
        pieceCells(map.have, total, cells), arrivingCells(map.arriving, total, cells),
    )
}

@Composable
internal fun PiecesPage(details: TorrentDetails, side: Dp) {
    if (TorrentTab.PIECES !in details.loaded) return Loading()
    val grid = details.pieces
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side))) {
        if (grid == null) Note(Res.string.torrent_no_pieces) else PieceMap(grid)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PieceMap(grid: PieceGrid) {
    val cells = grid.cells
    Text(
        stringResource(Res.string.torrent_pieces_line, grid.done, grid.total), Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        style = MaterialTheme.typography.bodyMedium,
    )
    val full = MaterialTheme.colorScheme.primary
    val empty = lerp(MaterialTheme.colorScheme.surface, MaterialTheme.colorScheme.outline, 0.65f)
    val coming = MaterialTheme.colorScheme.tertiary
    val rows = (cells.size + PIECE_COLUMNS - 1) / PIECE_COLUMNS
    Canvas(Modifier.fillMaxWidth().padding(horizontal = 16.dp).height(10.dp * rows)) {
        val w = size.width / PIECE_COLUMNS
        val h = size.height / rows
        cells.forEachIndexed { i, part ->
            val color = if (i in grid.arriving && part < 1f) coming else lerp(empty, full, part)
            drawRect(color, Offset(i % PIECE_COLUMNS * w, i / PIECE_COLUMNS * h), Size(w - 1.dp.toPx(), h - 1.dp.toPx()))
        }
    }
    FlowRow(Modifier.padding(horizontal = 16.dp, vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
        Legend(full, Res.string.torrent_piece_here)
        Legend(coming, Res.string.torrent_piece_arriving)
        Legend(empty, Res.string.torrent_piece_missing)
    }
}

@Composable
private fun Legend(color: Color, text: StringResource) = Row(
    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
) {
    Box(Modifier.size(12.dp).background(color, MaterialTheme.shapes.extraSmall))
    Text(stringResource(text), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** Which pieces are here, as one line from the first to the last. */
@Composable
internal fun PieceBar(grid: PieceGrid, modifier: Modifier) {
    val full = MaterialTheme.colorScheme.primary
    val empty = MaterialTheme.colorScheme.surfaceContainerHighest
    val coming = MaterialTheme.colorScheme.tertiary
    val said = stringResource(Res.string.torrent_pieces_line, grid.done, grid.total)
    val mirrored = LocalLayoutDirection.current == LayoutDirection.Rtl
    Canvas(modifier.clip(CircleShape).background(empty).semantics { contentDescription = said }) {
        val w = size.width / grid.cells.size.coerceAtLeast(1)
        grid.cells.forEachIndexed { i, part ->
            val color = if (i in grid.arriving && part < 1f) coming else lerp(empty, full, part)
            val place = if (mirrored) grid.cells.size - 1 - i else i
            // A little wider, so no line shows between two cells.
            if (color != empty) drawRect(color, Offset(place * w, 0f), Size(w + 0.5f, size.height))
        }
    }
}

private fun stopLabel(stop: String) = when (stop) {
    "AWAITING_CONSENT" -> Res.string.torrent_stop_consent
    "DECLINED" -> Res.string.torrent_stop_declined
    "RATIO", "SEEDING_TIME", "INACTIVE", "OTHER_SEEDS" -> Res.string.torrent_stop_limit
    "METERED" -> Res.string.torrent_stop_metered
    "BACKGROUND" -> Res.string.torrent_stop_background
    "WAITING" -> Res.string.torrent_stop_waiting
    else -> Res.string.torrent_stop_user
}

internal fun ratioText(percent: UInt): String = String.format(Locale.getDefault(), "%.2f", percent.toLong() / 100.0)

internal fun shareLabel(choice: String) = when (choice) {
    "UNLIMITED" -> Res.string.torrent_share_unlimited
    "OWN" -> Res.string.torrent_share_own
    else -> Res.string.torrent_share_global
}

@Composable
internal fun SharingPage(details: TorrentDetails, side: Dp, onLimits: () -> Unit) {
    if (TorrentTab.SHARING !in details.loaded) return Loading()
    val s = details.sharing ?: return
    @Composable
    fun line(label: StringResource, value: String) = Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
        Text(stringResource(label), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium)
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side))) {
        line(Res.string.torrent_uploaded, Format.bytes(s.uploaded.toLong()))
        line(Res.string.torrent_ratio_label, ratioText(s.ratioPercent))
        line(Res.string.torrent_shared_for, durationText(s.seedingMs.toLong() / 1000))
        if (s.timeLeftMs >= 0) line(Res.string.torrent_share_left, durationText(s.timeLeftMs / 1000))
        line(Res.string.torrent_share_limits, stringResource(shareLabel(s.choice)))
        s.stopped?.let { Text(stringResource(stopLabel(it)), Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.bodyMedium) }
        FilledTonalButton(onClick = onLimits, Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
            Text(stringResource(Res.string.torrent_share_limits))
        }
    }
}

@Composable
private fun NumberField(value: String, label: StringResource, onChange: (String) -> Unit) = OutlinedTextField(
    value, { v -> onChange(v.filter { it.isDigit() }.take(7)) }, label = { Text(stringResource(label)) },
    supportingText = { Text(stringResource(Res.string.settings_torrent_zero_none)) },
    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), singleLine = true, modifier = Modifier.fillMaxWidth(),
)

@Composable
internal fun TorrentLimitsDialog(vm: MainViewModel, item: DownloadItem, onDone: () -> Unit) {
    val torrents = vm.controller.torrents
    var down by remember { mutableStateOf((item.speedLimit / 1024).toString()) }
    var up by remember { mutableStateOf("0") }
    var peers by remember { mutableStateOf("0") }
    LaunchedEffect(item.id) {
        val now = withContext(Dispatchers.IO) { torrents.torrentSharing(item.id) } ?: return@LaunchedEffect
        up = (now.uploadLimit / 1024u).toString()
        peers = now.peerLimit.toString()
    }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(Res.string.torrent_limits)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                NumberField(down, Res.string.torrent_limit_down) { down = it }
                NumberField(up, Res.string.torrent_limit_up) { up = it }
                OutlinedTextField(
                    peers, { v -> peers = v.filter { it.isDigit() }.take(5) }, label = { Text(stringResource(Res.string.settings_torrent_peers)) },
                    supportingText = { Text(stringResource(Res.string.torrent_zero_settings)) },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(onClick = {
                torrents.setTorrentLimits(
                    item.id, (down.toULongOrNull() ?: 0u) * 1024u, (up.toULongOrNull() ?: 0u) * 1024u, peers.toUIntOrNull() ?: 0u,
                )
                onDone()
            }) { Text(stringResource(Res.string.action_apply)) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

/** The torrents' own sharing limits; several are shown with the first one's. */
@Composable
fun ShareLimitsDialog(vm: MainViewModel, ids: List<Long>, onDone: () -> Unit) {
    val torrents = vm.controller.torrents
    var choice by remember { mutableStateOf("GLOBAL") }
    var ratio by remember { mutableStateOf("0") }
    var minutes by remember { mutableStateOf("0") }
    var idle by remember { mutableStateOf("0") }
    var before by remember { mutableStateOf<FfiShareLimits?>(null) }
    LaunchedEffect(ids) {
        val now = withContext(Dispatchers.IO) { torrents.torrentSharing(ids.first()) } ?: return@LaunchedEffect
        choice = now.choice
        ratio = now.limits.ratioPercent.coerceAtLeast(0).toString()
        minutes = now.limits.seedingMinutes.coerceAtLeast(0).toString()
        idle = now.limits.inactiveMinutes.coerceAtLeast(0).toString()
        before = now.limits
    }
    fun limit(text: String) = text.toLongOrNull()?.takeIf { it > 0 } ?: -1L
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(stringResource(Res.string.torrent_share_limits)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState())) {
                listOf(
                    "GLOBAL" to Res.string.torrent_share_global,
                    "UNLIMITED" to Res.string.torrent_share_unlimited,
                    "OWN" to Res.string.torrent_share_own,
                ).forEach { (value, label) ->
                    Row(Modifier.fillMaxWidth().clickable { choice = value }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        RadioButton(choice == value, null)
                        Spacer(Modifier.width(12.dp))
                        Text(stringResource(label))
                    }
                }
                if (choice == "OWN") {
                    NumberField(ratio, Res.string.torrent_share_ratio_percent) { ratio = it }
                    NumberField(minutes, Res.string.torrent_share_minutes) { minutes = it }
                    NumberField(idle, Res.string.torrent_share_idle_minutes) { idle = it }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = before != null,
                onClick = {
                    before?.copy(ratioPercent = limit(ratio), seedingMinutes = limit(minutes), inactiveMinutes = limit(idle))
                        ?.let { torrents.setTorrentShare(ids, choice, it) }
                    onDone()
                },
            ) { Text(stringResource(Res.string.action_apply)) }
        },
        dismissButton = { TextButton(onClick = onDone) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

/** Peers the user banned, for the BitTorrent settings. */
@Composable
fun BannedPeers(controller: DownloadController) {
    val scope = rememberCoroutineScope()
    var changes by remember { mutableStateOf(0) }
    val banned by refreshed(emptyList<String>(), changes) { controller.torrents.bannedTorrentPeers() }
    if (banned.isEmpty()) return
    Column {
        Text(stringResource(Res.string.settings_torrent_banned), style = MaterialTheme.typography.titleSmall)
        banned.forEach { ip ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Dns, null, Modifier.size(18.dp))
                Spacer(Modifier.width(12.dp))
                Text(ip, Modifier.weight(1f))
                TextButton(onClick = {
                    scope.launch(Dispatchers.IO) {
                        controller.torrents.unbanTorrentPeers(listOf(ip))
                        changes++
                    }
                }) { Text(stringResource(Res.string.torrent_unban)) }
            }
        }
    }
}
