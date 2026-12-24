package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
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
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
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
    vm: MainViewModel, item: DownloadItem, missing: Boolean, onFindFile: () -> Unit, onOpenLog: () -> Unit, onBack: () -> Unit,
) {
    val torrents = vm.controller.torrents
    val id = item.id
    val details = remember(id) { TorrentDetails() }
    val pager = rememberPagerState { TorrentTab.entries.size }
    val scope = rememberCoroutineScope()
    var confirmDelete by rememberSaveable { mutableStateOf(false) }
    var confirmRestart by rememberSaveable { mutableStateOf(false) }
    var limits by rememberSaveable { mutableStateOf(false) }
    var shareLimits by rememberSaveable { mutableStateOf(false) }
    LoadDetails(torrents, item, TorrentTab.entries[pager.settledPage], details)

    Scaffold(
        topBar = {
            TorrentTopBar(
                vm, item, missing,
                onLimits = { limits = true }, onShareLimits = { shareLimits = true }, onDelete = { confirmDelete = true }, onBack = onBack,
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
                        )
                        TorrentTab.FILES -> FilesPage(torrents, id, details, side)
                        TorrentTab.TRACKERS -> TrackersPage(torrents, id, item.status.canPause, details, side)
                        TorrentTab.PEERS -> PeersPage(torrents, id, details, side)
                        TorrentTab.PIECES -> PiecesPage(details, side)
                        TorrentTab.SHARING -> SharingPage(details, side) { shareLimits = true }
                        TorrentTab.INFO -> InfoPage(vm, item, side, onOpenLog)
                    }
                }
            }
        }
    }

    if (limits) TorrentLimitsDialog(vm, item) { limits = false }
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TorrentTopBar(
    vm: MainViewModel, item: DownloadItem, missing: Boolean,
    onLimits: () -> Unit, onShareLimits: () -> Unit, onDelete: () -> Unit, onBack: () -> Unit,
) {
    val platform = LocalPlatformUi.current
    val torrents = vm.controller.torrents
    val ids = listOf(item.id)
    var menu by remember { mutableStateOf(false) }

    @Composable
    fun action(text: StringResource, icon: ImageVector, run: () -> Unit) =
        IconButton(onClick = run) { Icon(icon, stringResource(text)) }

    @Composable
    fun entry(text: StringResource, icon: ImageVector, run: () -> Unit) = DropdownMenuItem(
        text = { Text(stringResource(text)) },
        leadingIcon = { Icon(icon, null) },
        onClick = { menu = false; run() },
    )
    TopAppBar(
        title = { Text(item.fileName, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        navigationIcon = { action(Res.string.action_back, Icons.AutoMirrored.Filled.ArrowBack, onBack) },
        actions = {
            when {
                missing -> Unit
                item.status == DownloadStatus.COMPLETED -> action(Res.string.action_open, Icons.Outlined.FolderOpen) { platform.open(item) }
                item.status.canPause -> action(
                    if (item.status.isSeeding) Res.string.torrent_stop_sharing else Res.string.action_pause, Icons.Default.Pause,
                ) { vm.pause(ids) }
                else -> action(Res.string.action_resume, Icons.Default.PlayArrow) { vm.resume(ids) }
            }
            Box {
                action(Res.string.action_more, Icons.Default.MoreVert) { menu = true }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    if (item.status == DownloadStatus.COMPLETED && !missing) {
                        entry(Res.string.torrent_share_now, Icons.Default.PlayArrow) { vm.resume(ids) }
                        entry(Res.string.action_show_in_folder, Icons.Outlined.FolderOpen) { platform.showInFolder(item) }
                    }
                    if (!item.status.isSeeding) entry(Res.string.torrent_force_start, Icons.Default.PlayArrow) { torrents.forceTorrents(ids) }
                    entry(Res.string.torrent_recheck, Icons.Outlined.VerifiedUser) { torrents.recheckTorrents(ids) }
                    if (item.status.canPause) entry(Res.string.torrent_reannounce, Icons.Default.Refresh) { torrents.reannounceTorrents(ids) }
                    HorizontalDivider()
                    entry(Res.string.torrent_share_limits, Icons.Default.Share, onShareLimits)
                    entry(Res.string.torrent_limits, Icons.Outlined.Speed, onLimits)
                    HorizontalDivider()
                    entry(Res.string.torrent_copy_magnet, Icons.Outlined.Link) { torrents.torrentMagnet(item.id, false)?.let(platform::copy) }
                    entry(Res.string.torrent_send, Icons.Default.Share) { platform.share(item) }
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
    onFind: () -> Unit, onRestart: () -> Unit, onRemove: () -> Unit,
) {
    val id = item.id
    val live by remember(id) { vm.torrentLive.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(null)
    val downloaded = item.downloadedBytes
    val total = item.totalBytes
    val wait = item.torrent?.wait?.takeIf { item.status == DownloadStatus.WAITING_NETWORK || item.status == DownloadStatus.PAUSED }
    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side)).padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (missing) MissingCard(onFind, onRestart, onRemove)
        ErrorCard(item, verified = true, onVerify = {})
        wait?.let { Text(stringResource(waitLabel(it)), style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.error) }
        Column {
            SelectionContainer { Text(item.fileName, style = MaterialTheme.typography.titleMedium) }
            Text(statusLabel(item.status), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            if (total > 0) "${downloaded * 100 / total}%" else Format.bytes(downloaded),
            style = MaterialTheme.typography.displaySmall, color = MaterialTheme.colorScheme.primary,
        )
        TorrentProgress(item.status, live, downloaded, total)
        val uploaded = live?.uploaded ?: details.sharing?.uploaded
        val ratio = live?.ratioPercent ?: details.sharing?.ratioPercent
        Figures(
            stringResource(Res.string.torrent_downloaded) to
                if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded),
            stringResource(Res.string.torrent_uploaded) to (uploaded?.let { Format.bytes(it.toLong()) } ?: "—"),
            stringResource(Res.string.torrent_ratio_label) to (ratio?.let(::ratioText) ?: "—"),
            stringResource(Res.string.torrent_connected_peers) to (live?.peers?.toString() ?: "—"),
            stringResource(Res.string.torrent_seeds) to (live?.seeds?.toString() ?: "—"),
            stringResource(Res.string.torrent_tab_pieces) to (piecesText(item) ?: "—"),
        )
    }
}

private fun piecesText(item: DownloadItem): String? =
    item.torrent?.takeIf { it.pieces > 0u }?.let { "${it.pieces} × ${Format.bytes(it.pieceLength.toLong())}" }

/** Labelled values in two columns, or one when the text is large. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Figures(vararg figures: Pair<String, String>) {
    val width = 140.dp * LocalDensity.current.fontScale
    FlowRow(
        Modifier.fillMaxWidth(), maxItemsInEachRow = 2,
        horizontalArrangement = Arrangement.spacedBy(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        figures.forEach { (label, value) -> Stat(label, value, Modifier.weight(1f).widthIn(min = width)) }
    }
}

@Composable
private fun TorrentProgress(status: DownloadStatus, live: FfiTorrentLive?, downloaded: Long, total: Long) {
    val done = if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f
    val checking = live?.checking ?: -1
    val buckets = live?.buckets?.takeIf { checking < 0 && it.isNotEmpty() }
    val bar = Modifier.fillMaxWidth().height(12.dp)
    if (buckets != null) PieceStrip(buckets, done, bar)
    else LinearProgressIndicator(progress = { if (checking >= 0) checking / 1000f else done }, modifier = bar, drawStopIndicator = {})
    if (live == null) return
    if (checking >= 0) {
        Text(stringResource(Res.string.torrent_checking, checking / 10), style = MaterialTheme.typography.titleSmall)
        return
    }
    val up = stringResource(Res.string.detail_upload_speed) to "↑ " + speedText(live.up.toLong())
    if (status.isSeeding) return Figures(up)
    val left = (total - downloaded).coerceAtLeast(0)
    val speed = live.down.toLong()
    Figures(
        stringResource(Res.string.detail_speed) to "↓ " + speedText(speed),
        up,
        stringResource(Res.string.detail_eta) to if (speed > 0 && left > 0) durationText(left / speed) else "—",
    )
}

/** Where in the torrent the pieces already here are; each of [buckets] is 0 to 255 full. */
@Composable
private fun PieceStrip(buckets: ByteArray, done: Float, modifier: Modifier) {
    val full = MaterialTheme.colorScheme.primary
    val empty = MaterialTheme.colorScheme.surfaceContainerHighest
    Canvas(modifier.clip(CircleShape).semantics { progressBarRangeInfo = ProgressBarRangeInfo(done, 0f..1f) }) {
        val w = size.width / buckets.size
        buckets.forEachIndexed { i, v ->
            drawRect(lerp(empty, full, (v.toInt() and 0xff) / 255f), Offset(i * w, 0f), Size(w + 1f, size.height))
        }
    }
}

@Composable
private fun InfoPage(vm: MainViewModel, item: DownloadItem, side: Dp, onOpenLog: () -> Unit) {
    val platform = LocalPlatformUi.current
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side))) {
        InfoRow(stringResource(Res.string.info_location), platform.describeLocation(item.storageKind, item.dirRef) + (item.subDir?.let { "/$it" } ?: ""))
        InfoRow(stringResource(Res.string.info_size), if (item.totalBytes >= 0) "${Format.bytes(item.totalBytes)} (${item.totalBytes} B)" else stringResource(Res.string.size_unknown))
        piecesText(item)?.let { InfoRow(stringResource(Res.string.torrent_tab_pieces), it) }
        if (item.torrent?.private == true) InfoRow(stringResource(Res.string.torrent_private), stringResource(Res.string.torrent_private_yes))
        item.torrent?.hash?.let { InfoRow(stringResource(Res.string.torrent_hash), it, mono = true, onLongClick = { platform.copy(it) }) }
        InfoRow(stringResource(Res.string.info_url), item.url, mono = true, onLongClick = { platform.copy(item.url) })
        InfoRow(stringResource(Res.string.info_speed_limit), if (item.speedLimit > 0) speedText(item.speedLimit) else stringResource(Res.string.unlimited))
        InfoRow(stringResource(Res.string.info_created), formatDate(item.createdAt))
        if (item.finishedAt > 0) InfoRow(stringResource(Res.string.info_finished), formatDate(item.finishedAt))
        item.torrent?.comment?.takeIf { it.isNotBlank() }?.let { InfoRow(stringResource(Res.string.torrent_comment), it) }
        Box(Modifier.padding(16.dp)) { LogCard(vm, item.id, onOpenLog) }
    }
}
