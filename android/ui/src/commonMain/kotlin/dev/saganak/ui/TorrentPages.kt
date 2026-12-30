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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.DeleteMode
import dev.saganak.core.ffi.FfiTorrentLive
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.SessionFrom
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings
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
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(pagePadding(side)).padding(horizontal = 16.dp)) {
        Column(Modifier.padding(top = 8.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            if (missing) MissingCard(onFind, onRestart, onRemove)
            HoldCard(vm, item, onOpenRules)
            ErrorCard(item, verified = true, onVerify = {})
            SummaryCard(item, live, details.bar, downloaded, wait) { vm.controller.torrents.useExistingFiles(listOf(id)) }
        }
        FigureTitle(stringResource(Res.string.figure_transfer))
        FigureTable(transferFigures(item, live, details, downloaded, activeOf(item, running)))
    }
}

private const val MINUTE_MS = 60_000L
private const val HOUR_MS = 60 * MINUTE_MS

/** An average over less time than this says nothing. */
private const val LEAST_AVERAGE_MS = 10_000L

/** Downloading beside uploading, then the peers. */
@Composable
private fun transferFigures(
    item: DownloadItem, live: FfiTorrentLive?, details: TorrentDetails, downloaded: Long, loadingMs: Long,
): List<Figure> {
    val sharing = details.sharing
    val general = details.general
    val flow = live?.takeIf { item.status == DownloadStatus.DOWNLOADING || item.status.isSeeding }
    val sinceStart = LocalSettings.current.torrentSessionFrom == SessionFrom.STARTED
    val sessionTip = stringResource(if (sinceStart) Res.string.figure_tip_session_started else Res.string.figure_tip_session)
    val uploaded = (live?.uploaded ?: sharing?.uploaded)?.toLong()
    val ratio = live?.ratioPercent ?: sharing?.ratioPercent
    val seedingMs = sharing?.seedingMs?.toLong() ?: 0L
    val activeMs = loadingMs + seedingMs
    val unlimited = stringResource(Res.string.unlimited)

    @Composable
    fun time(ms: Long) = if (ms < 1000) "—" else durationText(ms / 1000)

    @Composable
    fun session(bytes: ULong?) = bytes?.takeIf { general != null && general.sessionDown + general.sessionUp > 0uL }
        ?.let { stringResource(Res.string.figure_session, Format.bytes(it.toLong())) }

    @Composable
    fun average(bytes: Long, ms: Long) =
        if (item.torrent?.useExisting == true || ms < LEAST_AVERAGE_MS || bytes <= 0) null
        else stringResource(Res.string.figure_average, speedText((bytes.toDouble() * 1000 / ms).toLong()))

    @Composable
    fun total(here: Long, all: Long) = when {
        here >= 0 && all >= 0 -> stringResource(Res.string.figure_total, here.toInt(), all.toInt())
        else -> maxOf(here, all).takeIf { it >= 0 }?.toString() ?: "—"
    }

    @Composable
    fun announce(ms: Long): String {
        if (ms < 0) return "—"
        if (ms < MINUTE_MS) return stringResource(Res.string.figure_announce_soon)
        val minutes = (ms + MINUTE_MS / 2) / MINUTE_MS
        val time = if (minutes < 60) "$minutes ${stringResource(Res.string.unit_minute)}" else durationText(minutes * 60)
        return stringResource(Res.string.figure_announce_in, time)
    }

    val down = flow?.down?.toLong() ?: 0L
    val left = when {
        item.status.isSeeding -> sharing?.timeLeftMs ?: -1L
        flow != null && down > 0 && item.totalBytes > downloaded -> ((item.totalBytes - downloaded) / down).coerceAtLeast(1) * 1000
        else -> -1L
    }
    val popularity = ratio?.takeIf { activeMs >= HOUR_MS }?.let { (it.toLong() * 24 * HOUR_MS / activeMs).toUInt() }
    return listOf(
        Figure(stringResource(Res.string.figure_active), time(activeMs)),
        Figure(stringResource(Res.string.detail_eta), time(left)),
        Figure(stringResource(Res.string.torrent_downloaded), Format.bytes(downloaded), session(general?.sessionDown), sessionTip),
        Figure(stringResource(Res.string.torrent_uploaded), uploaded?.let { Format.bytes(it) } ?: "—", session(general?.sessionUp), sessionTip),
        Figure(
            stringResource(Res.string.figure_down_speed), if (flow != null && !item.status.isSeeding) speedText(down) else "—",
            average(downloaded, loadingMs),
        ),
        Figure(stringResource(Res.string.figure_up_speed), flow?.let { speedText(it.up.toLong()) } ?: "—", average(uploaded ?: 0L, activeMs)),
        Figure(stringResource(Res.string.figure_down_limit), if (item.speedLimit > 0) speedText(item.speedLimit) else unlimited),
        Figure(
            stringResource(Res.string.figure_up_limit),
            sharing?.let { s -> if (s.uploadLimit > 0uL) speedText(s.uploadLimit.toLong()) else unlimited } ?: "—",
        ),
        Figure(stringResource(Res.string.torrent_ratio_label), ratio?.let(::ratioText) ?: "—"),
        Figure(
            stringResource(Res.string.figure_popularity), popularity?.let(::ratioText) ?: "—",
            tip = stringResource(Res.string.figure_tip_popularity),
        ),
        Figure(stringResource(Res.string.torrent_shared_for), time(seedingMs)),
        Figure(stringResource(Res.string.figure_announce), announce(general?.nextAnnounceMs ?: -1L), tip = stringResource(Res.string.figure_tip_announce)),
        Figure(
            stringResource(Res.string.detail_connections),
            general?.takeIf { it.connections >= 0 }?.let { stringResource(Res.string.figure_max, it.connections.toInt(), it.peerLimit.toInt()) } ?: "—",
        ),
        Figure(
            stringResource(Res.string.torrent_seeds), total(general?.seeds ?: -1L, general?.swarmSeeds ?: -1L),
            tip = stringResource(Res.string.figure_tip_seeds),
        ),
        Figure(stringResource(Res.string.figure_peers), total(general?.others ?: -1L, general?.swarmLeechers ?: -1L)),
        Figure(
            stringResource(Res.string.figure_wasted), general?.let { Format.bytes(it.wasted.toLong()) } ?: "—",
            tip = stringResource(if (sinceStart) Res.string.figure_tip_wasted_started else Res.string.figure_tip_wasted),
        ),
        Figure(
            stringResource(Res.string.figure_complete),
            general?.let { if (it.completeAt > 0) formatDate(it.completeAt) else stringResource(Res.string.figure_never) } ?: "—",
            tip = stringResource(Res.string.figure_tip_complete),
        ),
    )
}

/** The torrent's state and progress. */
@Composable
private fun SummaryCard(item: DownloadItem, live: FfiTorrentLive?, bar: PieceGrid?, downloaded: Long, wait: String?, onUseExisting: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val total = item.totalBytes
    Surface(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.extraLarge, color = colors.surfaceContainer) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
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
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    stringResource(Res.string.figure_progress), Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyMedium, color = colors.onSurfaceVariant,
                )
                Text(
                    if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded),
                    style = MaterialTheme.typography.bodyMedium,
                )
            }
            TorrentProgress(item.status, live, bar, downloaded, total)
            wait?.let { Text(stringResource(waitLabel(it)), style = MaterialTheme.typography.bodyMedium, color = colors.error) }
            if (wait == "ForeignFiles") FilledTonalButton(onClick = onUseExisting) { Text(stringResource(Res.string.torrent_error_use_existing)) }
        }
    }
}

private fun piecesText(item: DownloadItem): String? =
    item.torrent?.takeIf { it.pieces > 0u }?.let { "${it.pieces} × ${Format.bytes(it.pieceLength.toLong())}" }

@Composable
private fun TorrentProgress(status: DownloadStatus, live: FfiTorrentLive?, bar: PieceGrid?, downloaded: Long, total: Long) {
    val done = if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f
    val checking = live?.checking ?: -1
    val size = Modifier.fillMaxWidth().height(8.dp)
    if (bar != null && checking < 0) PieceBar(bar, size) else LinearProgressIndicator(
        progress = { if (checking >= 0) checking / 1000f else done },
        modifier = size,
        drawStopIndicator = {},
    )
    if (checking >= 0) Text(
        stringResource(if (status == DownloadStatus.MOVING) Res.string.torrent_moving else Res.string.torrent_checking, checking / 10),
        style = MaterialTheme.typography.bodyMedium,
    )
}

@Composable
private fun infoFigures(item: DownloadItem, details: TorrentDetails): List<Figure> {
    val torrent = item.torrent
    val total = torrent?.pieces?.toInt() ?: 0
    val pieces = details.general?.pieces
    val have = remember(pieces) { pieces?.have?.sumOf { (it.toInt() and 0xff).countOneBits() } }
    val origin = details.origin
    return listOf(
        Figure(stringResource(Res.string.info_size), if (item.totalBytes >= 0) Format.bytes(item.totalBytes) else "—"),
        Figure(stringResource(Res.string.torrent_tab_files), torrent?.files?.takeIf { it > 0u }?.toString() ?: "—"),
        Figure(
            stringResource(Res.string.torrent_tab_pieces), piecesText(item) ?: "—",
            have?.takeIf { total > 0 }?.let {
                if (it >= total) stringResource(Res.string.figure_have_all) else stringResource(Res.string.figure_have, it)
            },
        ),
        Figure(
            stringResource(Res.string.figure_private),
            stringResource(if (torrent?.private == true) Res.string.figure_private_yes else Res.string.figure_private_no),
        ),
        Figure(stringResource(Res.string.info_created), formatDate(item.createdAt)),
        Figure(stringResource(Res.string.info_finished), if (item.finishedAt > 0) formatDate(item.finishedAt) else "—"),
        Figure(stringResource(Res.string.figure_created), origin?.createdAt?.takeIf { it > 0 }?.let(::formatDate) ?: "—"),
        Figure(stringResource(Res.string.figure_created_by), origin?.createdBy ?: "—"),
    )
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
    fun row(label: StringResource, value: String, mono: Boolean = false) =
        InfoRow(stringResource(label), value, mono = mono, strong = true, onLongClick = { platform.copy(value) })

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
        val inset = Modifier.padding(horizontal = 16.dp)
        FigureTitle(stringResource(Res.string.figure_information), inset)
        FigureTable(infoFigures(item, details), inset)
        row(Res.string.figure_name, item.fileName)
        row(Res.string.info_location, platform.describeLocation(item.storageKind, item.dirRef) + (item.subDir?.let { "/$it" } ?: ""))
        ownRuleText(item)?.let { row(Res.string.info_network_rule, it) }
        torrent?.hash?.let { row(Res.string.torrent_hash, it, mono = true) }
        torrent?.magnet?.let { row(Res.string.figure_magnet, it, mono = true) }
        torrent?.comment?.takeIf { it.isNotBlank() }?.let { row(Res.string.torrent_comment, it) }
        FigureTitle(stringResource(Res.string.figure_limits), inset)
        val down = if (item.speedLimit > 0) speedText(item.speedLimit) else unlimited
        val up = sharing?.uploadLimit?.toLong()?.takeIf { it > 0 }?.let { speedText(it) } ?: unlimited
        choice(Res.string.torrent_limits, "$down ↓  •  $up ↑", onLimits)
        choice(Res.string.torrent_share_limits, sharing?.let { stringResource(shareLabel(it.choice)) } ?: "—", onShareLimits)
        Box(Modifier.padding(16.dp)) { LogCard(vm, item.id, onOpenLog) }
    }
}
