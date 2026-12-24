package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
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
import dev.saganak.core.ffi.FfiTracker
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/** [watch]: the figures the core has to be asked to keep coming while the tab is open. */
internal enum class TorrentTab(val title: StringResource, val watch: String?) {
    FILES(Res.string.torrent_tab_files, "FILES"),
    TRACKERS(Res.string.torrent_tab_trackers, "TRACKERS"),
    PEERS(Res.string.torrent_tab_peers, null),
    PIECES(Res.string.torrent_tab_pieces, "PIECES"),
    SHARING(Res.string.torrent_tab_sharing, null),
}

private const val REFRESH_MS = 2_000L
private const val TRACKER_REFRESH_MS = 10_000L

/** How full each of the map's [cells] is, 0 to 1. */
internal data class PieceGrid(val done: Int, val total: Int, val cells: List<Float>)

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
                    TorrentTab.PIECES -> details.pieces = io { torrents.torrentPieces(id)?.let(::pieceGrid) }
                    TorrentTab.SHARING -> details.sharing = io { torrents.torrentSharing(id) }
                }
                details.loaded += tab
                if (running) delay(if (tab == TorrentTab.TRACKERS) TRACKER_REFRESH_MS else REFRESH_MS)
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
private fun <T> refreshed(initial: T, vararg keys: Any?, read: suspend () -> T): State<T> {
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TorrentActions(vm: MainViewModel, item: DownloadItem) {
    val platform = LocalPlatformUi.current
    val torrents = vm.controller.torrents
    var limits by remember { mutableStateOf(false) }
    var sharing by remember { mutableStateOf(false) }

    @Composable
    fun action(text: StringResource, icon: ImageVector, run: () -> Unit) = FilledTonalButton(onClick = run) {
        Icon(icon, null, Modifier.size(18.dp))
        Spacer(Modifier.width(6.dp))
        Text(stringResource(text))
    }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (item.status != DownloadStatus.SEEDING) {
            action(Res.string.torrent_force_start, Icons.Default.PlayArrow) { torrents.forceTorrents(listOf(item.id)) }
        }
        action(Res.string.torrent_recheck, Icons.Outlined.VerifiedUser) { torrents.recheckTorrents(listOf(item.id)) }
        action(Res.string.torrent_reannounce, Icons.Default.Refresh) { torrents.reannounceTorrents(listOf(item.id)) }
        action(Res.string.torrent_share_limits, Icons.Default.Share) { sharing = true }
        action(Res.string.torrent_limits, Icons.Outlined.Speed) { limits = true }
        action(Res.string.torrent_copy_magnet, Icons.Outlined.Link) { torrents.torrentMagnet(item.id, false)?.let(platform::copy) }
    }
    if (limits) TorrentLimitsDialog(vm, item) { limits = false }
    if (sharing) ShareLimitsDialog(vm, listOf(item.id)) { sharing = false }
}

/** A torrent's files, trackers, peers, pieces and sharing; only the open tab is read. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TorrentCard(vm: MainViewModel, item: DownloadItem) {
    val torrents = vm.controller.torrents
    var tab by rememberSaveable { mutableStateOf(TorrentTab.FILES) }
    val details = remember(item.id) { TorrentDetails() }
    LoadDetails(torrents, item, tab, details)
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TorrentTab.entries.forEach { t ->
                    FilterChip(tab == t, { tab = t }, { Text(stringResource(t.title), maxLines = 1) })
                }
            }
            when (tab) {
                TorrentTab.FILES -> FilesTab(torrents, item.id, details)
                TorrentTab.TRACKERS -> TrackersTab(torrents, item.id, details)
                TorrentTab.PEERS -> PeersTab(torrents, item.id, details)
                TorrentTab.PIECES -> PiecesTab(details)
                TorrentTab.SHARING -> SharingTab(details)
            }
        }
    }
}

@Composable
private fun Note(text: StringResource) =
    Text(stringResource(text), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

private fun priorityLabel(priority: String) = when (priority) {
    "SKIP" -> Res.string.torrent_priority_skip
    "HIGH" -> Res.string.torrent_priority_high
    "MAXIMUM" -> Res.string.torrent_priority_maximum
    else -> Res.string.torrent_priority_normal
}

@Composable
private fun FilesTab(torrents: CoreInterface, id: Long, details: TorrentDetails) {
    val scope = rememberCoroutineScope()
    var search by remember { mutableStateOf("") }
    val files = details.files
    val shown = remember(files, search) { if (search.isBlank()) files else files.filter { it.path.contains(search.trim(), ignoreCase = true) } }

    fun choose(rows: List<FfiTorrentFileRow>, priority: String) {
        scope.launch(Dispatchers.IO) {
            runCatching { torrents.setTorrentPriorities(id, rows.map { it.index }, priority) }
            details.changes++
        }
    }
    if (files.isEmpty()) return Note(Res.string.torrent_no_file_list)
    if (files.size > 10) OutlinedTextField(
        search, { search = it }, label = { Text(stringResource(Res.string.torrent_search_files)) },
        singleLine = true, modifier = Modifier.fillMaxWidth(),
    )
    if (files.size > 1) Row {
        TextButton(onClick = { choose(shown.filter { it.priority == "SKIP" }, "NORMAL") }) { Text(stringResource(Res.string.torrent_all)) }
        TextButton(onClick = { choose(shown.filter { it.priority != "SKIP" }, "SKIP") }) { Text(stringResource(Res.string.torrent_none)) }
    }
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 420.dp)) {
        items(shown, key = { it.index.toInt() }) { file ->
            var menu by remember { mutableStateOf(false) }
            Box {
                Column(Modifier.fillMaxWidth().clickable { menu = true }.padding(vertical = 6.dp)) {
                    Text(file.path, style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    val size = file.size.toLong()
                    val got = if (file.done) size else details.have.getOrNull(file.index.toInt())?.toLong()
                    Text(
                        buildString {
                            append(Format.bytes(size))
                            if (got != null && size > 0) append(" · ").append(got * 100 / size).append('%')
                            append(" · ").append(stringResource(priorityLabel(file.priority)))
                        },
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    listOf("MAXIMUM", "HIGH", "NORMAL", "SKIP").forEach { p ->
                        DropdownMenuItem(
                            text = { Text(stringResource(priorityLabel(p))) },
                            leadingIcon = { if (file.priority == p) Icon(Icons.Default.Check, null) },
                            onClick = { choose(listOf(file), p); menu = false },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun TrackersTab(torrents: CoreInterface, id: Long, details: TorrentDetails) {
    var editing by remember { mutableStateOf(false) }
    val trackers = details.trackers
    if (trackers.isEmpty()) Note(Res.string.torrent_no_trackers)
    trackers.forEach { t ->
        Column(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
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
            Text(
                listOfNotNull(state, t.detail, counts).joinToString(" · "),
                style = MaterialTheme.typography.bodySmall,
                color = if (t.state == "FAILED") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    TextButton(onClick = { editing = true }) { Text(stringResource(Res.string.torrent_edit_trackers)) }
    if (editing) LinesDialog(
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
private fun PeersTab(torrents: CoreInterface, id: Long, details: TorrentDetails) {
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    var adding by remember { mutableStateOf(false) }
    val peers = details.peers
    if (peers.isEmpty()) Note(Res.string.torrent_no_peers)
    LazyColumn(Modifier.fillMaxWidth().heightIn(max = 420.dp)) {
        items(peers, key = { it.addr }) { peer ->
            var menu by remember { mutableStateOf(false) }
            Box {
                Column(Modifier.fillMaxWidth().clickable { menu = true }.padding(vertical = 6.dp)) {
                    Text(listOfNotNull(peer.addr, peer.client).joinToString(" · "), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        "↓ ${speedText(peer.downBps.toLong())} · ↑ ${speedText(peer.upBps.toLong())} · " +
                            "${Format.bytes(peer.downloaded.toLong())} / ${Format.bytes(peer.uploaded.toLong())}",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    DropdownMenuItem(
                        text = { Text(stringResource(Res.string.torrent_copy_address)) },
                        onClick = { platform.copy(peer.addr); menu = false },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(Res.string.torrent_ban_peer)) },
                        onClick = {
                            scope.launch(Dispatchers.IO) {
                                torrents.banTorrentPeers(listOf(peer.addr))
                                details.changes++
                            }
                            menu = false
                        },
                    )
                }
            }
        }
    }
    TextButton(onClick = { adding = true }) { Text(stringResource(Res.string.torrent_add_peers)) }
    if (adding) LinesDialog(
        title = Res.string.torrent_add_peers,
        hint = Res.string.torrent_add_peers_hint,
        read = { "" },
        save = { text ->
            val report = runCatching { torrents.addTorrentPeers(id, text.lines()) }.getOrNull()
            if (report != null && report.bad.isEmpty() && report.refused.isEmpty()) null else Res.string.torrent_bad_peers
        },
    ) { adding = false; details.changes++ }
}

private const val PIECE_COLUMNS = 40
private const val PIECE_ROWS = 25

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

private fun pieceGrid(map: FfiPieces): PieceGrid {
    val total = map.total.toInt()
    return PieceGrid(map.have.sumOf { (it.toInt() and 0xff).countOneBits() }, total, pieceCells(map.have, total, PIECE_COLUMNS * PIECE_ROWS))
}

@Composable
private fun PiecesTab(details: TorrentDetails) {
    val grid = details.pieces ?: return Note(Res.string.torrent_no_pieces)
    val cells = grid.cells
    Text(stringResource(Res.string.torrent_pieces_line, grid.done, grid.total), style = MaterialTheme.typography.bodyMedium)
    val full = MaterialTheme.colorScheme.primary
    val empty = MaterialTheme.colorScheme.surfaceContainerHighest
    val rows = (cells.size + PIECE_COLUMNS - 1) / PIECE_COLUMNS
    Canvas(Modifier.fillMaxWidth().height(10.dp * rows)) {
        val w = size.width / PIECE_COLUMNS
        val h = size.height / rows
        cells.forEachIndexed { i, part ->
            drawRect(lerp(empty, full, part), Offset(i % PIECE_COLUMNS * w, i / PIECE_COLUMNS * h), Size(w - 1.dp.toPx(), h - 1.dp.toPx()))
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

private fun ratioText(percent: UInt) = "${percent / 100u}.${(percent % 100u).toString().padStart(2, '0')}"

@Composable
private fun SharingTab(details: TorrentDetails) {
    val s = details.sharing ?: return
    @Composable
    fun line(label: StringResource, value: String) = Row(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
        Text(stringResource(label), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium)
    }
    line(Res.string.torrent_uploaded, Format.bytes(s.uploaded.toLong()))
    line(Res.string.torrent_ratio_label, ratioText(s.ratioPercent))
    line(Res.string.torrent_shared_for, durationText(s.seedingMs.toLong() / 1000))
    if (s.timeLeftMs >= 0) line(Res.string.torrent_share_left, durationText(s.timeLeftMs / 1000))
    s.stopped?.let { Text(stringResource(stopLabel(it)), style = MaterialTheme.typography.bodyMedium) }
}

@Composable
private fun NumberField(value: String, label: StringResource, onChange: (String) -> Unit) = OutlinedTextField(
    value, { v -> onChange(v.filter { it.isDigit() }.take(7)) }, label = { Text(stringResource(label)) },
    supportingText = { Text(stringResource(Res.string.settings_torrent_zero_none)) },
    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number), singleLine = true, modifier = Modifier.fillMaxWidth(),
)

@Composable
private fun TorrentLimitsDialog(vm: MainViewModel, item: DownloadItem, onDone: () -> Unit) {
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
