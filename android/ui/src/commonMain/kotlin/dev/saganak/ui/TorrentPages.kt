package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.DeleteMode
import dev.saganak.core.ffi.FfiTorrentLive
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/** A torrent's details in pages that are swiped or picked from the tabs; only the settled page is read. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TorrentDetailScreen(
    vm: MainViewModel, item: DownloadItem, missing: Boolean, onFindFile: () -> Unit, onOpenLog: () -> Unit,
    onOpenRules: (String) -> Unit, onBack: () -> Unit,
) {
    val torrents = vm.controller.torrents
    val id = item.id
    val details = remember(id) { vm.torrentDetails(id) }
    val pager = rememberPagerState { TorrentTab.entries.size }
    val scope = rememberCoroutineScope()
    val onTop = LocalPageOnTop.current
    var confirmDelete by rememberSaveable { mutableStateOf(false) }
    var confirmRestart by rememberSaveable { mutableStateOf(false) }
    var limits by rememberSaveable { mutableStateOf(false) }
    var shareLimits by rememberSaveable { mutableStateOf(false) }
    var renaming by rememberSaveable { mutableStateOf(false) }
    var moving by rememberSaveable { mutableStateOf(false) }
    LoadDetails(torrents, item, TorrentTab.entries[pager.settledPage], details)

    Scaffold(
        topBar = {
            TorrentTopBar(
                vm, item, missing,
                onLimits = { limits = true }, onShareLimits = { shareLimits = true }, onRename = { renaming = true }, onMove = { moving = true },
                onDelete = { confirmDelete = true }, onBack = onBack,
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            PrimaryScrollableTabRow(pager.currentPage, edgePadding = 8.dp) {
                TorrentTab.entries.forEachIndexed { i, tab ->
                    Tab(
                        pager.currentPage == i, { scope.launch { pager.animateScrollToPage(i) } },
                        text = { Text(stringResource(tab.title), maxLines = 1) },
                    )
                }
            }
            BoxWithConstraints(Modifier.weight(1f)) {
                val side = ((maxWidth - 840.dp) / 2).coerceAtLeast(0.dp)
                HorizontalPager(pager, Modifier.fillMaxSize()) { page ->
                    when (TorrentTab.entries[page]) {
                        TorrentTab.STATUS -> StatusPage(
                            vm, item, missing, details, side,
                            onFind = onFindFile, onRestart = { confirmRestart = true }, onRemove = { confirmDelete = true },
                            onOpenRules = onOpenRules,
                        )
                        TorrentTab.FILES -> FilesPage(vm, id, details, side, open = pager.settledPage == page)
                        TorrentTab.TRACKERS -> TrackersPage(torrents, id, item.status.canPause, details, side)
                        TorrentTab.PEERS -> PeersPage(torrents, id, details, side)
                        TorrentTab.PIECES -> PiecesPage(details, side)
                        TorrentTab.SHARING -> SharingPage(details, side) { shareLimits = true }
                        TorrentTab.INFO -> InfoPage(vm, item, details, side, { limits = true }, { shareLimits = true }, onOpenLog)
                    }
                }
            }
        }
    }

    if (!onTop) return
    if (limits) TorrentLimitsDialog(vm, item) { limits = false; details.changes++ }
    if (renaming) RenameTorrent(vm, id, item.fileName) { renaming = false; details.changes++ }
    if (moving) MoveTorrent(vm, id) { moving = false }
    if (shareLimits) ShareLimitsDialog(vm, listOf(id)) { shareLimits = false; details.changes++ }
    if (confirmRestart) {
        RestartDialog(1, item.downloadedBytes, onConfirm = { vm.restart(listOf(id)); confirmRestart = false }, onDismiss = { confirmRestart = false })
    }
    if (confirmDelete) {
        DeleteDialog(1, onConfirm = { mode ->
            vm.delete(listOf(id), mode)
            confirmDelete = false
            if (mode != DeleteMode.FILES) onBack()
        }, onDismiss = { confirmDelete = false })
    }
}

private const val MAX_TITLE = 15

/** The name as it fits next to the buttons; the page shows all of it. */
private fun shortName(name: String): String {
    if (name.codePointCount(0, name.length) <= MAX_TITLE) return name
    return name.substring(0, name.offsetByCodePoints(0, MAX_TITLE)).trimEnd() + "…"
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TorrentTopBar(
    vm: MainViewModel, item: DownloadItem, missing: Boolean,
    onLimits: () -> Unit, onShareLimits: () -> Unit, onRename: () -> Unit, onMove: () -> Unit, onDelete: () -> Unit, onBack: () -> Unit,
) {
    val platform = LocalPlatformUi.current
    val torrents = vm.controller.torrents
    val ids = listOf(item.id)
    val sendTo = rememberDeviceSender(vm.controller) {}
    val sendLabel = sendLabel(vm.controller)
    var menu by remember { mutableStateOf(false) }

    @Composable
    fun action(text: StringResource, icon: ImageVector, run: () -> Unit) =
        IconButton(onClick = run) { Icon(icon, stringResource(text)) }

    @Composable
    fun entry(text: String, icon: ImageVector, run: () -> Unit) = DropdownMenuItem(
        text = { Text(text, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        leadingIcon = { Icon(icon, null) },
        onClick = { menu = false; run() },
    )

    @Composable
    fun entry(text: StringResource, icon: ImageVector, run: () -> Unit) = entry(stringResource(text), icon, run)

    TopAppBar(
        title = { Text(shortName(item.fileName), maxLines = 1, overflow = TextOverflow.Ellipsis) },
        navigationIcon = { action(Res.string.action_back, Icons.AutoMirrored.Filled.ArrowBack, onBack) },
        actions = {
            when {
                missing -> Unit
                item.status == DownloadStatus.COMPLETED -> action(Res.string.torrent_share_now, Icons.Default.PlayArrow) { vm.resume(ids) }
                item.status.canPause -> action(
                    if (item.status.isSeeding) Res.string.torrent_stop_sharing else Res.string.action_pause, Icons.Default.Pause,
                ) { vm.pause(ids) }
                else -> action(Res.string.action_resume, Icons.Default.PlayArrow) { vm.resume(ids) }
            }
            action(Res.string.torrent_recheck, Icons.Outlined.VerifiedUser) { vm.recheckConfirm.value = item.id }
            Box {
                action(Res.string.action_more, Icons.Default.MoreVert) { menu = true }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    if (item.status == DownloadStatus.COMPLETED && !missing) {
                        entry(Res.string.action_open, Icons.AutoMirrored.Outlined.OpenInNew) { platform.open(item) }
                        entry(Res.string.action_show_in_folder, Icons.Outlined.FolderOpen) { platform.showInFolder(item) }
                    }
                    if (!item.status.isSeeding) entry(Res.string.torrent_force_start, Icons.Default.PlayArrow) { torrents.forceTorrents(ids) }
                    if (item.status.canPause) entry(Res.string.torrent_reannounce, Icons.Default.Refresh) { torrents.reannounceTorrents(ids) }
                    HorizontalDivider()
                    entry(Res.string.torrent_share_limits, Icons.Default.Share, onShareLimits)
                    entry(Res.string.torrent_limits, Icons.Outlined.Speed, onLimits)
                    HorizontalDivider()
                    entry(Res.string.torrent_rename, Icons.Outlined.Edit, onRename)
                    entry(Res.string.torrent_move, Icons.Outlined.FolderOpen, onMove)
                    entry(Res.string.torrent_copy_magnet, Icons.Outlined.Link) { torrents.torrentMagnet(item.id, false)?.let(platform::copy) }
                    entry(Res.string.torrent_send, Icons.Default.Share) { platform.share(item) }
                    if (sendLabel != null) entry(sendLabel, Icons.Outlined.Devices) { sendTo { device -> vm.controller.sendDownloads(device, ids) } }
                    HorizontalDivider()
                    entry(Res.string.action_delete, Icons.Default.Delete, onDelete)
                }
            }
        },
    )
}

/** Why a torrent waits, from the core's `WaitReason`. */
private fun waitLabel(wait: String): StringResource = when (wait) {
    "BindUnsupported" -> Res.string.torrent_wait_bind
    "ProxyUnsupported" -> Res.string.torrent_wait_proxy_unsupported
    "ProxyMissing" -> Res.string.torrent_wait_proxy_missing
    "AdapterGone" -> Res.string.torrent_wait_adapter
    "PortBusy" -> Res.string.torrent_wait_port
    "DiskAlmostFull" -> Res.string.torrent_wait_disk_full
    "DiskGone" -> Res.string.torrent_wait_disk_gone
    "NoFilesSelected" -> Res.string.torrent_wait_no_files
    "ForeignFiles" -> Res.string.torrent_wait_other_files
    else -> Res.string.status_waiting_network
}

@Composable
private fun StatusPage(
    vm: MainViewModel, item: DownloadItem, missing: Boolean, details: TorrentDetails, side: Dp,
    onFind: () -> Unit, onRestart: () -> Unit, onRemove: () -> Unit, onOpenRules: (String) -> Unit,
) {
    val id = item.id
    val live by remember(id) { vm.torrentLive.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(null)
    val running by remember(id) { vm.live.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(null)
    val downloaded = downloadedOf(item, running)
    val total = item.totalBytes
    val wait = item.torrent?.wait?.takeIf { item.status == DownloadStatus.WAITING_NETWORK || item.status == DownloadStatus.PAUSED }
    val uploaded = live?.uploaded ?: details.sharing?.uploaded
    val ratio = live?.ratioPercent ?: details.sharing?.ratioPercent
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side)).padding(horizontal = 16.dp)) {
        Column(Modifier.padding(top = 8.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            if (missing) MissingCard(onFind, onRestart, onRemove)
            HoldCard(vm, item, onOpenRules)
            ErrorCard(item, verified = true, onVerify = {})
            SummaryCard(item, live, downloaded, wait) { vm.controller.torrents.useExistingFiles(listOf(id)) }
        }
        FigureRow(
            stringResource(Res.string.torrent_downloaded) to
                if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded),
            stringResource(Res.string.torrent_uploaded) to (uploaded?.let { Format.bytes(it.toLong()) } ?: "—"),
        )
        HorizontalDivider()
        FigureRow(
            stringResource(Res.string.torrent_connected_peers) to (live?.peers?.toString() ?: "—"),
            stringResource(Res.string.torrent_seeds) to (live?.seeds?.toString() ?: "—"),
        )
        HorizontalDivider()
        FigureRow(
            stringResource(Res.string.torrent_ratio_label) to (ratio?.let(::ratioText) ?: "—"),
            stringResource(Res.string.torrent_shared_for) to (details.sharing?.let { durationText(it.seedingMs.toLong() / 1000) } ?: "—"),
        )
        HorizontalDivider()
        FigureRow(
            stringResource(Res.string.info_created) to formatDate(item.createdAt),
            stringResource(Res.string.info_finished) to if (item.finishedAt > 0) formatDate(item.finishedAt) else "—",
        )
        ownRuleText(item)?.let {
            HorizontalDivider()
            FigureRow(stringResource(Res.string.info_network_rule) to it)
        }
        piecesText(item)?.let {
            HorizontalDivider()
            FigureRow(stringResource(Res.string.torrent_tab_pieces) to it)
        }
    }
}

/** The torrent's name, state, progress and speeds. */
@Composable
private fun SummaryCard(item: DownloadItem, live: FfiTorrentLive?, downloaded: Long, wait: String?, onUseExisting: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val total = item.totalBytes
    Surface(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.extraLarge, color = colors.surfaceContainer) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            SelectionContainer { Text(item.fileName, style = MaterialTheme.typography.titleLarge, color = colors.primary) }
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) {
                    Surface(shape = CircleShape, color = colors.surfaceContainerHighest) {
                        Text(statusLabel(item.status), Modifier.padding(horizontal = 14.dp, vertical = 6.dp), style = MaterialTheme.typography.labelLarge)
                    }
                }
                Text(
                    if (total > 0) stringResource(Res.string.percent, downloaded * 100 / total) else Format.bytes(downloaded),
                    style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold,
                )
            }
            TorrentProgress(item.status, live, downloaded, total)
            wait?.let { Text(stringResource(waitLabel(it)), style = MaterialTheme.typography.bodyMedium, color = colors.error) }
            if (wait == "ForeignFiles") FilledTonalButton(onClick = onUseExisting) { Text(stringResource(Res.string.torrent_error_use_existing)) }
        }
    }
}

private fun piecesText(item: DownloadItem): String? =
    item.torrent?.takeIf { it.pieces > 0u }?.let { "${it.pieces} × ${Format.bytes(it.pieceLength.toLong())}" }

/** Labelled values at both ends of a row, or below each other when the text is large. */
@Composable
private fun FigureRow(vararg figures: Pair<String, String>) {
    val modifier = Modifier.fillMaxWidth().padding(vertical = 14.dp)

    @Composable
    fun figure(figure: Pair<String, String>, end: Boolean, modifier: Modifier) =
        Column(modifier, Arrangement.spacedBy(4.dp), if (end) Alignment.End else Alignment.Start) {
            val align = if (end) TextAlign.End else TextAlign.Start
            FigureLabel(figure.first)
            Text(figure.second, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = align)
        }
    if (LocalDensity.current.fontScale > 1.3f) {
        Column(modifier, Arrangement.spacedBy(14.dp)) { figures.forEach { figure(it, false, Modifier) } }
    } else Row(modifier, Arrangement.spacedBy(16.dp)) {
        figures.forEachIndexed { i, it -> figure(it, i > 0, Modifier.weight(1f)) }
    }
}

@Composable
private fun TorrentProgress(status: DownloadStatus, live: FfiTorrentLive?, downloaded: Long, total: Long) {
    val done = if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f
    val checking = live?.checking ?: -1
    LinearProgressIndicator(
        progress = { if (checking >= 0) checking / 1000f else done },
        modifier = Modifier.fillMaxWidth().height(8.dp),
        drawStopIndicator = {},
    )
    val style = MaterialTheme.typography.bodyMedium
    if (checking >= 0) return Text(stringResource(if (status == DownloadStatus.MOVING) Res.string.torrent_moving else Res.string.torrent_checking, checking / 10), style = style)
    val down = live?.down?.toLong() ?: 0L
    val up = "${speedText(live?.up?.toLong() ?: 0L)} ↑"
    val left = (total - downloaded).coerceAtLeast(0)
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(if (status.isSeeding) up else "${speedText(down)} ↓  •  $up", Modifier.weight(1f), style = style)
        if (!status.isSeeding && down > 0 && left > 0) Text(durationText(left / down), style = style)
    }
}

@Composable
private fun InfoPage(
    vm: MainViewModel, item: DownloadItem, details: TorrentDetails, side: Dp,
    onLimits: () -> Unit, onShareLimits: () -> Unit, onOpenLog: () -> Unit,
) {
    val platform = LocalPlatformUi.current
    val torrent = item.torrent
    val sharing = details.sharing
    val unlimited = stringResource(Res.string.unlimited)

    @Composable
    fun row(label: StringResource, value: String, copy: Boolean = false) =
        InfoRow(stringResource(label), value, mono = copy, strong = true, onLongClick = if (copy) ({ platform.copy(value) }) else null)

    @Composable
    fun choice(label: StringResource, value: String, onClick: () -> Unit) {
        Row(
            Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f), Arrangement.spacedBy(4.dp)) {
                FigureLabel(stringResource(label))
                Text(value, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Icon(Icons.Outlined.Edit, null, tint = MaterialTheme.colorScheme.primary)
        }
        HorizontalDivider(Modifier.padding(horizontal = 16.dp))
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side))) {
        row(Res.string.info_location, platform.describeLocation(item.storageKind, item.dirRef) + (item.subDir?.let { "/$it" } ?: ""))
        Box(Modifier.padding(horizontal = 16.dp)) {
            FigureRow(
                stringResource(Res.string.info_size) to if (item.totalBytes >= 0) Format.bytes(item.totalBytes) else stringResource(Res.string.size_unknown),
                stringResource(Res.string.torrent_tab_files) to (torrent?.files?.takeIf { it > 0u }?.toString() ?: "—"),
            )
        }
        HorizontalDivider(Modifier.padding(horizontal = 16.dp))
        val down = if (item.speedLimit > 0) speedText(item.speedLimit) else unlimited
        val up = sharing?.uploadLimit?.toLong()?.takeIf { it > 0 }?.let { speedText(it) } ?: unlimited
        choice(Res.string.torrent_limits, "$down ↓  •  $up ↑", onLimits)
        choice(Res.string.torrent_share_limits, sharing?.let { stringResource(shareLabel(it.choice)) } ?: "—", onShareLimits)
        if (torrent?.private == true) row(Res.string.torrent_private, stringResource(Res.string.torrent_private_yes))
        torrent?.hash?.let { row(Res.string.torrent_hash, it, copy = true) }
        row(Res.string.info_url, item.url, copy = true)
        torrent?.comment?.takeIf { it.isNotBlank() }?.let { row(Res.string.torrent_comment, it) }
        Box(Modifier.padding(16.dp)) { LogCard(vm, item.id, onOpenLog) }
    }
}
