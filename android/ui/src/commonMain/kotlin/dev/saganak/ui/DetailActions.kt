package dev.saganak.ui

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.outlined.Bolt
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.DataUsage
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.LinearScale
import androidx.compose.material.icons.outlined.Podcasts
import androidx.compose.material.icons.outlined.Shuffle
import androidx.compose.material.icons.outlined.Speed
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.ui.graphics.vector.ImageVector
import dev.saganak.core.SendState
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.engine.Dash
import dev.saganak.engine.Hls
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource

/** A tab of a details page. [watch]: the figures the core has to be asked to keep coming while a torrent's tab is open. */
enum class DetailTab(val title: StringResource, val watch: String? = null) {
    STATUS(Res.string.torrent_tab_status, "PIECES"),
    STREAM(Res.string.stream_tab),
    SOURCES(Res.string.parts_sources),
    FILES(Res.string.torrent_tab_files, "FILES"),
    PEERS(Res.string.torrent_tab_peers),
    TRACKERS(Res.string.torrent_tab_trackers, "TRACKERS"),
    PIECES(Res.string.torrent_tab_pieces, "PIECES"),
    SHARING(Res.string.torrent_tab_sharing),
    INFO(Res.string.torrent_tab_info),
}

/** An HLS or DASH stream, whose parts can be seen one by one. */
val DownloadItem.hasParts: Boolean get() = mimeType == Hls.MIME || mimeType == Dash.MIME

fun detailTabs(item: DownloadItem): List<DetailTab> = when {
    item.isTorrent -> listOf(
        DetailTab.STATUS, DetailTab.FILES, DetailTab.PEERS, DetailTab.TRACKERS, DetailTab.PIECES, DetailTab.SHARING, DetailTab.INFO,
    )
    item.fromDevice != null -> SENT_TABS
    item.hasParts -> listOf(DetailTab.STATUS, DetailTab.STREAM, DetailTab.SOURCES, DetailTab.INFO)
    else -> listOf(DetailTab.STATUS, DetailTab.SOURCES, DetailTab.INFO)
}

/** The tabs of files that go from one device to another. */
val SENT_TABS = listOf(DetailTab.STATUS, DetailTab.INFO)

enum class DetailAction(val title: StringResource, val icon: ImageVector) {
    PAUSE(Res.string.action_pause, Icons.Default.Pause),
    RESUME(Res.string.action_resume, Icons.Default.PlayArrow),
    RETRY(Res.string.action_retry, Icons.Default.PlayArrow),
    STOP_RECORDING(Res.string.live_stop, Icons.Default.Stop),
    OPEN(Res.string.action_open, Icons.Outlined.FolderOpen),
    SHOW_IN_FOLDER(Res.string.action_show_in_folder, Icons.Outlined.FolderOpen),
    LIMITS(Res.string.action_limits, Icons.Outlined.Speed),
    MIRRORS(Res.string.action_mirrors, Icons.Outlined.Dns),
    SEND(Res.string.send_files_title, Icons.Outlined.Devices),
    REFRESH_LINK(Res.string.action_refresh_link, Icons.Default.Link),
    RESTART(Res.string.action_restart, Icons.Default.Refresh),
    DIAGNOSE(Res.string.diag_check, Icons.Default.Search),
    VERIFY(Res.string.action_verify, Icons.Outlined.VerifiedUser),
    COPY_LINK(Res.string.action_copy_link, Icons.Outlined.ContentCopy),
    RETRY_FAILED_PARTS(Res.string.stream_retry_failed, Icons.Default.Refresh),
    MERGE(Res.string.stream_merge, Icons.Default.Check),

    STOP_SHARING(Res.string.torrent_stop_sharing, Icons.Default.Pause),
    SHARE_NOW(Res.string.torrent_share_now, Icons.Default.PlayArrow),
    TORRENT_LIMITS(Res.string.torrent_limits, Icons.Outlined.Speed),
    RECHECK(Res.string.diag_again, Icons.Outlined.VerifiedUser),
    FORCE_START(Res.string.torrent_force_start, Icons.Outlined.Bolt),
    IN_ORDER(Res.string.torrent_in_order, Icons.Outlined.LinearScale),
    ANY_ORDER(Res.string.torrent_any_order, Icons.Outlined.Shuffle),
    REANNOUNCE(Res.string.torrent_reannounce, Icons.Outlined.Podcasts),
    SHARE_LIMITS(Res.string.torrent_share_limits, Icons.Outlined.DataUsage),
    RENAME(Res.string.torrent_rename, Icons.Outlined.Edit),
    MOVE(Res.string.torrent_move, Icons.AutoMirrored.Outlined.DriveFileMove),
    COPY_MAGNET(Res.string.torrent_copy_magnet, Icons.Outlined.ContentCopy),

    SEND_AGAIN(Res.string.sent_again, Icons.Default.Refresh),
    PICK_AGAIN(Res.string.sent_pick, Icons.Default.Refresh),
    STOP_SENDING(Res.string.action_cancel, Icons.Default.Close),
    SEND_ELSEWHERE(Res.string.sent_elsewhere, Icons.Outlined.Devices),
}

/** What can be done on a details page, the most useful first: [tiles] are buttons on it, the rest is in the [menu]. */
data class PageActions(val tiles: List<DetailAction>, val menu: List<DetailAction>) {
    constructor(all: List<DetailAction>) : this(all.take(TILES), all.drop(TILES))

    companion object {
        const val TILES = 4
    }
}

/** [paired]: whether there is a device to send to. */
fun downloadActions(item: DownloadItem, missing: Boolean, recording: Boolean, paired: Boolean): PageActions {
    val own = item.fromDevice == null
    val send = DetailAction.SEND.takeIf { paired && (own || item.isOneFile && !missing) }
    val copy = DetailAction.COPY_LINK.takeIf { own }
    val restart = DetailAction.RESTART.takeUnless { item.givenOnce }
    if (missing) return PageActions(emptyList(), listOfNotNull(DetailAction.VERIFY, send, copy))
    if (item.status == DownloadStatus.COMPLETED) return PageActions(listOfNotNull(DetailAction.OPEN, DetailAction.VERIFY, restart, send, copy))

    val limits = DetailAction.LIMITS
    val refresh = DetailAction.REFRESH_LINK.takeIf { own }
    val mirrors = DetailAction.MIRRORS.takeIf { own && !item.hasParts }
    val failed = item.status == DownloadStatus.FAILED
    val main = when {
        recording -> DetailAction.STOP_RECORDING
        item.status.canPause -> DetailAction.PAUSE
        failed -> DetailAction.RETRY
        else -> DetailAction.RESUME
    }
    val diagnose = DetailAction.DIAGNOSE.takeIf { failed && own }
    return PageActions(
        when {
            item.status == DownloadStatus.REVIEW ->
                listOfNotNull(DetailAction.RETRY_FAILED_PARTS, DetailAction.MERGE, refresh, limits, restart, send, mirrors)
            own && item.status.canResume && item.errorKind == ErrorKind.LINK_EXPIRED ->
                listOfNotNull(refresh, main, limits, restart, diagnose, mirrors, send)
            failed -> listOfNotNull(main, refresh, limits, restart, diagnose, mirrors, send)
            item.hasParts -> listOfNotNull(main, limits, restart, send, refresh)
            else -> listOfNotNull(main, limits, mirrors, send, refresh, restart)
        },
    )
}

fun torrentActions(item: DownloadItem, missing: Boolean, paired: Boolean): PageActions {
    val status = item.status
    val whole = !missing && (status == DownloadStatus.COMPLETED || status.isSeeding)
    val open = DetailAction.OPEN.takeIf { whole }
    val send = DetailAction.SEND.takeIf { paired }
    val first = when {
        status.isSeeding -> listOfNotNull(DetailAction.STOP_SHARING, DetailAction.TORRENT_LIMITS, open, send, DetailAction.RECHECK)
        status == DownloadStatus.COMPLETED ->
            listOfNotNull(open, DetailAction.SHARE_NOW.takeUnless { missing }, DetailAction.TORRENT_LIMITS, send, DetailAction.RECHECK)
        else -> {
            val main = if (status.canPause) DetailAction.PAUSE else if (status == DownloadStatus.FAILED) DetailAction.RETRY else DetailAction.RESUME
            listOfNotNull(main, DetailAction.TORRENT_LIMITS, DetailAction.RECHECK, send)
        }
    }
    val all = first + listOfNotNull(
        DetailAction.SHOW_IN_FOLDER.takeIf { whole },
        DetailAction.REANNOUNCE.takeIf { status.canPause },
        DetailAction.FORCE_START.takeUnless { status.isSeeding },
        (if (item.torrent?.inOrder == true) DetailAction.ANY_ORDER else DetailAction.IN_ORDER)
            .takeUnless { status.isSeeding || status == DownloadStatus.COMPLETED },
        DetailAction.SHARE_LIMITS, DetailAction.RENAME, DetailAction.MOVE, DetailAction.COPY_MAGNET,
    )
    return if (missing) PageActions(emptyList(), all) else PageActions(all)
}

/** [pick]: the files have to be picked again. [opens]: one of them can be opened here. [others]: another device is paired. */
fun sendActions(state: SendState, pick: Boolean, opens: Boolean, others: Boolean): PageActions = PageActions(
    listOfNotNull(
        when {
            state.canPause -> DetailAction.PAUSE
            state == SendState.PAUSED -> DetailAction.RESUME
            state.canRepeat -> if (pick) DetailAction.PICK_AGAIN else DetailAction.SEND_AGAIN
            else -> null
        },
        DetailAction.STOP_SENDING.takeIf { state.canStop },
        DetailAction.OPEN.takeIf { opens },
        DetailAction.SEND_ELSEWHERE.takeIf { others && !pick },
    ),
)
