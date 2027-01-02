package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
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
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.layout.heightIn
import dev.saganak.core.LiveStats
import org.jetbrains.compose.resources.pluralStringResource

/** A torrent's details; only the settled tab is read. */
@Composable
fun TorrentDetailScreen(
    vm: MainViewModel, item: DownloadItem, missing: Boolean, onFindFile: () -> Unit, onOpenLog: () -> Unit,
    onOpenRules: (String) -> Unit, onBack: () -> Unit,
) {
    val torrents = vm.controller.torrents
    val platform = LocalPlatformUi.current
    val id = item.id
    val details = remember(id) { vm.torrentDetails(id) }
    val tabs = detailTabs(item)
    val pager = rememberPagerState { tabs.size }
    val onTop = LocalPageOnTop.current
    val sendTo = rememberDeviceSender(vm.controller) {}
    var confirmDelete by rememberSaveable { mutableStateOf(false) }
    var confirmRestart by rememberSaveable { mutableStateOf(false) }
    var limits by rememberSaveable { mutableStateOf(false) }
    var shareLimits by rememberSaveable { mutableStateOf(false) }
    var renaming by rememberSaveable { mutableStateOf(false) }
    var moving by rememberSaveable { mutableStateOf(false) }
    LoadDetails(torrents, item, tabs[pager.settledPage], details)
    val uploads = rememberSpeeds(item.status.isSeeding) { vm.torrentLive.value[id]?.up?.toLong() ?: 0L }
    val actions = torrentActions(item, missing, paired = sendLabel(vm.controller) != null)

    fun act(action: DetailAction) {
        val ids = listOf(id)
        when (action) {
            DetailAction.PAUSE, DetailAction.STOP_SHARING -> vm.pause(ids)
            DetailAction.RESUME, DetailAction.RETRY, DetailAction.SHARE_NOW -> vm.resume(ids)
            DetailAction.OPEN -> platform.open(item)
            DetailAction.SHOW_IN_FOLDER -> platform.showInFolder(item)
            DetailAction.SEND -> sendTo { device -> vm.controller.sendDownloads(device, ids) }
            DetailAction.RECHECK -> vm.recheckConfirm.value = id
            DetailAction.FORCE_START -> vm.forceTorrents(ids)
            DetailAction.IN_ORDER, DetailAction.ANY_ORDER -> torrents.setTorrentsInOrder(ids, action == DetailAction.IN_ORDER)
            DetailAction.REANNOUNCE -> torrents.reannounceTorrents(ids)
            DetailAction.COPY_MAGNET -> torrents.torrentMagnet(id, false)?.let(platform::copy)
            DetailAction.TORRENT_LIMITS -> limits = true
            DetailAction.SHARE_LIMITS -> shareLimits = true
            DetailAction.RENAME -> renaming = true
            DetailAction.MOVE -> moving = true
            else -> Unit
        }
    }

    DetailPage(
        tabs, pager, item.fileName,
        topBar = {
            DetailTopBar(
                onBack, onShare = { platform.share(item) }, onDelete = { confirmDelete = true }, menu = actions.menu,
                shareLabel = Res.string.torrent_send, onAction = ::act,
            )
        },
        progress = { torrentProgress(vm, item, details, uploads) },
    ) { tab, side ->
        when (tab) {
            DetailTab.FILES -> FilesPage(vm, id, details, side, open = tabs[pager.settledPage] == tab)
            DetailTab.TRACKERS -> TrackersPage(torrents, id, item.status.canPause, details, side)
            DetailTab.PEERS -> PeersPage(torrents, id, item.torrent?.pieces?.toInt() ?: 0, details, side)
            DetailTab.PIECES -> PiecesPage(details, side)
            DetailTab.SHARING -> SharingPage(item, details, side) { shareLimits = true }
            DetailTab.INFO -> TorrentInfoPage(vm, item, details, side, { limits = true }, { shareLimits = true }, onOpenLog)
            else -> StatusColumn(side) {
                val wrong = item.errorKind != null && !item.waitsForDevice
                val files = item.torrent?.files?.toInt() ?: 0
                DetailHead(
                    categoryIcon(item.category), item.fileName,
                    listOfNotNull(
                        if (missing) stringResource(Res.string.file_missing) else if (wrong && item.status == DownloadStatus.CONNECTING) failureLabel(item) else statusLabel(item),
                        if (files > 0) pluralStringResource(Res.plurals.files_count, files, files) else null,
                    ).joinToString(" · "),
                    failed = wrong || missing,
                )
                ProgressCard(torrentProgress(vm, item, details, uploads))
                if (missing) MissingCard(onFindFile, onRestart = { confirmRestart = true }, onRemove = { confirmDelete = true })
                WaitCard(item) { torrents.useExistingFiles(listOf(id)) }
                HoldCard(vm, item, onOpenRules)
                ErrorCard(item, verified = true, onVerify = {})
                ActionTiles(actions.tiles, onAction = ::act)
                DetailCard {
                    CardTitle(stringResource(Res.string.figure_transfer))
                    FigureTable(transferFigures(vm, item, details))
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
    "OtherAppOpen" -> Res.string.torrent_wait_other_app
    else -> Res.string.status_waiting_network
}

@Composable
private fun WaitCard(item: DownloadItem, onUseExisting: () -> Unit) {
    val wait = item.torrent?.wait?.takeIf { item.status == DownloadStatus.WAITING_NETWORK || item.status == DownloadStatus.PAUSED } ?: return
    val borrowed = item.borrowedFrom != null && wait == "ForeignFiles"
    NoticeCard(
        stringResource(if (borrowed) Res.string.torrent_wait_not_its_files else waitLabel(wait)),
        if (borrowed) stringResource(Res.string.torrent_wait_not_its_files_text) else null,
    ) {
        if (wait == "ForeignFiles") FilledTonalButton(onClick = onUseExisting) { Text(stringResource(Res.string.torrent_error_use_existing)) }
    }
}

/** The torrent's live figures, here so that only what shows them is drawn again. */
@Composable
private fun torrentLive(vm: MainViewModel, id: Long): FfiTorrentLive? {
    val live by remember(id) { vm.torrentLive.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(vm.torrentLive.value[id])
    return live
}

@Composable
private fun liveStats(vm: MainViewModel, id: Long): LiveStats? {
    val live by remember(id) { vm.live.map { it[id] }.distinctUntilChanged() }.collectAsStateWithLifecycle(vm.live.value[id])
    return live
}

/** [uploads]: the upload speeds seen so far. */
@Composable
private fun torrentProgress(vm: MainViewModel, item: DownloadItem, details: TorrentDetails, uploads: List<Long>): Progress {
    val live = torrentLive(vm, item.id)
    val running = liveStats(vm, item.id)
    val status = item.status
    val downloaded = downloadedOf(item, running)
    val total = item.totalBytes
    val flow = live?.takeIf { status == DownloadStatus.DOWNLOADING || status.isSeeding }
    val checking = live?.checking ?: -1
    val bar = details.bar
    val fraction = if (checking >= 0) checking / 1000f else if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f
    val down = flow?.down?.toLong() ?: 0L
    val up = flow?.let { speedText(it.up.toLong()) }
    val peers = stringResource(Res.string.torrent_tab_peers) to (flow?.peers?.toString() ?: "—")
    val uploaded = stringResource(Res.string.torrent_uploaded) to ((live?.uploaded ?: details.sharing?.uploaded)?.let { Format.bytes(it.toLong()) } ?: "—")
    val ratio = stringResource(Res.string.torrent_ratio_label) to ((live?.ratioPercent ?: details.sharing?.ratioPercent)?.let(::ratioText) ?: "—")
    return Progress(
        if (total > 0) stringResource(Res.string.percent, downloaded * 100 / total) else Format.bytes(downloaded),
        when {
            total <= 0 -> stringResource(Res.string.size_unknown)
            status.isSeeding || status == DownloadStatus.COMPLETED -> Format.bytes(total)
            else -> "${Format.bytes(downloaded)} / ${Format.bytes(total)}"
        },
        fraction,
        if (bar == null || checking >= 0) fillTo(fraction) else pieceFills(bar),
        when {
            status.isSeeding -> listOf(stringResource(Res.string.detail_upload_speed) to (up ?: "—"), uploaded, ratio, peers)
            status == DownloadStatus.COMPLETED -> listOf(
                uploaded, ratio,
                stringResource(Res.string.figure_active) to timeText(activeOf(item, running) + (details.sharing?.seedingMs?.toLong() ?: 0L)),
                stringResource(Res.string.info_finished) to clockTime(item.finishedAt),
            )
            else -> listOf(
                stringResource(Res.string.detail_download_speed) to (if (flow == null) "—" else speedText(down)),
                stringResource(Res.string.detail_upload_speed) to (up ?: "—"),
                stringResource(Res.string.detail_eta) to
                    if (down > 0 && total > downloaded) timeText(((total - downloaded) / down).coerceAtLeast(1) * 1000) else "—",
                peers,
            )
        },
        speed = if (status.isSeeding) up else if (flow != null) speedText(down) else null,
        history = if (status.isSeeding) uploads else running?.history,
        note = if (checking < 0) null
        else stringResource(if (status == DownloadStatus.MOVING) Res.string.torrent_moving else Res.string.torrent_checking, checking / 10),
        failed = status == DownloadStatus.FAILED || item.errorKind != null && !item.waitsForDevice,
    )
}

/** Which pieces are here, each cell as full as it is. */
private fun pieceFills(grid: PieceGrid): List<Fill> = grid.cells.mapIndexedNotNull { i, part ->
    if (part > 0f) Fill(i.toFloat() / grid.cells.size, (i + 1f) / grid.cells.size, part) else null
}

private const val MINUTE_MS = 60_000L

/** An average over less time than this says nothing. */
private const val LEAST_AVERAGE_MS = 10_000L

@Composable
private fun transferFigures(vm: MainViewModel, item: DownloadItem, details: TorrentDetails): List<Figure> {
    val live = torrentLive(vm, item.id)
    val running = liveStats(vm, item.id)
    val sharing = details.sharing
    val general = details.general
    val whole = item.status.isSeeding || item.status == DownloadStatus.COMPLETED
    val downloaded = downloadedOf(item, running)
    val loadingMs = activeOf(item, running)
    val sinceStart = LocalSettings.current.torrentSessionFrom == SessionFrom.STARTED
    val sessionTip = stringResource(if (sinceStart) Res.string.figure_tip_session_started else Res.string.figure_tip_session)
    val uploaded = (live?.uploaded ?: sharing?.uploaded)?.toLong()
    val ratio = live?.ratioPercent ?: sharing?.ratioPercent
    val seedingMs = sharing?.seedingMs?.toLong() ?: 0L
    val activeMs = loadingMs + seedingMs
    val unlimited = stringResource(Res.string.unlimited)

    @Composable
    fun session(bytes: ULong?) = bytes?.takeIf { general != null && general.sessionDown + general.sessionUp > 0uL }
        ?.let { stringResource(Res.string.figure_session, Format.bytes(it.toLong())) }

    @Composable
    fun average(bytes: Long, ms: Long) =
        if (item.torrent?.useExisting == true || ms < LEAST_AVERAGE_MS || bytes <= 0) "—"
        else speedText((bytes.toDouble() * 1000 / ms).toLong())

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

    return listOfNotNull(
        Figure(stringResource(Res.string.figure_active), timeText(activeMs)),
        if (whole) Figure(stringResource(Res.string.torrent_shared_for), timeText(seedingMs))
        else Figure(stringResource(Res.string.torrent_ratio_label), ratio?.let(::ratioText) ?: "—"),
        Figure(stringResource(Res.string.torrent_downloaded), Format.bytes(downloaded), session(general?.sessionDown), sessionTip),
        Figure(stringResource(Res.string.torrent_uploaded), uploaded?.let { Format.bytes(it) } ?: "—", session(general?.sessionUp), sessionTip),
        Figure(
            stringResource(Res.string.torrent_seeds), total(general?.seeds ?: -1L, general?.swarmSeeds ?: -1L),
            tip = stringResource(Res.string.figure_tip_seeds),
        ),
        Figure(stringResource(Res.string.figure_announce), announce(general?.nextAnnounceMs ?: -1L), tip = stringResource(Res.string.figure_tip_announce)),
        if (whole) null
        else Figure(stringResource(Res.string.figure_down_limit), if (item.speedLimit > 0) speedText(item.speedLimit) else unlimited),
        Figure(
            stringResource(Res.string.figure_up_limit),
            sharing?.let { s -> if (s.uploadLimit > 0uL) speedText(s.uploadLimit.toLong()) else unlimited } ?: "—",
        ),
        Figure(
            stringResource(Res.string.figure_wasted), general?.let { Format.bytes(it.wasted.toLong()) } ?: "—",
            tip = stringResource(if (sinceStart) Res.string.figure_tip_wasted_started else Res.string.figure_tip_wasted),
        ),
        Figure(stringResource(Res.string.figure_peers), total(general?.others ?: -1L, general?.swarmLeechers ?: -1L)),
        Figure(stringResource(Res.string.figure_down_average), average(downloaded, loadingMs)),
        Figure(stringResource(Res.string.figure_up_average), average(uploaded ?: 0L, activeMs)),
        Figure(
            stringResource(Res.string.detail_connections),
            general?.takeIf { it.connections >= 0 }?.let { stringResource(Res.string.figure_max, it.connections.toInt(), it.peerLimit.toInt()) } ?: "—",
        ),
        Figure(
            stringResource(Res.string.figure_complete),
            general?.let { if (it.completeAt > 0) formatDate(it.completeAt) else stringResource(Res.string.figure_never) } ?: "—",
            tip = stringResource(Res.string.figure_tip_complete),
        ),
    )
}

private fun piecesText(item: DownloadItem): String? =
    item.torrent?.takeIf { it.pieces > 0u }?.let { "${it.pieces} × ${Format.bytes(it.pieceLength.toLong())}" }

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
private fun TorrentInfoPage(
    vm: MainViewModel, item: DownloadItem, details: TorrentDetails, side: Dp,
    onLimits: () -> Unit, onShareLimits: () -> Unit, onOpenLog: () -> Unit,
) = TabColumn(side) {
    val platform = LocalPlatformUi.current
    val torrent = item.torrent
    val sharing = details.sharing
    val unlimited = stringResource(Res.string.unlimited)

    @Composable
    fun row(label: StringResource, value: String, mono: Boolean = false) =
        InfoRow(stringResource(label), value, mono, inset = 0.dp) { platform.copy(value) }

    @Composable
    fun choice(label: StringResource, value: String, onClick: () -> Unit) = Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).heightIn(min = 48.dp).padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(stringResource(label), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(value, style = MaterialTheme.typography.bodyMedium)
        }
        Icon(Icons.Outlined.Edit, null, tint = MaterialTheme.colorScheme.primary)
    }

    DetailCard {
        CardTitle(stringResource(Res.string.torrent_tab_info))
        FigureTable(infoFigures(item, details))
        row(Res.string.figure_name, item.fileName)
        row(Res.string.info_location, platform.describeLocation(item.storageKind, item.dirRef) + (item.subDir?.let { "/$it" } ?: ""))
        ownRuleText(item)?.let { row(Res.string.info_network_rule, it) }
        torrent?.hash?.let { row(Res.string.torrent_hash, it, mono = true) }
        torrent?.magnet?.let { row(Res.string.figure_magnet, it, mono = true) }
        torrent?.comment?.takeIf { it.isNotBlank() }?.let { row(Res.string.torrent_comment, it) }
    }
    DetailCard {
        CardTitle(stringResource(Res.string.figure_limits))
        val down = if (item.speedLimit > 0) speedText(item.speedLimit) else unlimited
        val up = sharing?.uploadLimit?.toLong()?.takeIf { it > 0 }?.let { speedText(it) } ?: unlimited
        choice(Res.string.torrent_limits, "$down ↓  •  $up ↑", onLimits)
        RowDivider()
        choice(Res.string.torrent_share_limits, sharing?.let { stringResource(shareLabel(it.choice)) } ?: "—", onShareLimits)
    }
    LogCard(vm, item.id, onOpenLog)
}
