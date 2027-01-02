package dev.saganak

import dev.saganak.core.SendState
import dev.saganak.core.ffi.FfiSentFile
import dev.saganak.core.ffi.FfiTorrentSummary
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.data.StorageKind
import dev.saganak.engine.Dash
import dev.saganak.engine.Hls
import dev.saganak.engine.SegmentState
import dev.saganak.engine.StreamSegmentInfo
import dev.saganak.engine.StreamSegmentStatus
import dev.saganak.ui.DetailAction
import dev.saganak.ui.DetailTab
import dev.saganak.ui.Fill
import dev.saganak.ui.PageActions
import dev.saganak.ui.SENT_TABS
import dev.saganak.ui.detailTabs
import dev.saganak.ui.downloadActions
import dev.saganak.ui.hostOf
import dev.saganak.ui.openable
import dev.saganak.ui.partFills
import dev.saganak.ui.segmentFills
import dev.saganak.ui.sendActions
import dev.saganak.ui.torrentActions
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

class DetailPagesTest {

    private val file = DownloadItem(url = "https://example.com/a.iso", fileName = "a.iso", status = DownloadStatus.DOWNLOADING)
    private val stream = file.copy(mimeType = Hls.MIME)
    private val torrent = file.copy(
        torrent = FfiTorrentSummary("00", "a", false, 1u, 1u, 1u, null, "ORIGINAL", null, null, false, null, false, false),
    )

    private fun download(item: DownloadItem, missing: Boolean = false, recording: Boolean = false, paired: Boolean = true) =
        downloadActions(item, missing, recording, paired)

    private fun actions(tiles: List<DetailAction>, vararg menu: DetailAction) = PageActions(tiles, menu.toList())

    @Test
    fun everyKindHasItsTabs() {
        assertEquals(listOf(DetailTab.STATUS, DetailTab.SOURCES, DetailTab.INFO), detailTabs(file))
        val streamTabs = listOf(DetailTab.STATUS, DetailTab.STREAM, DetailTab.SOURCES, DetailTab.INFO)
        assertEquals(streamTabs, detailTabs(stream))
        assertEquals(streamTabs, detailTabs(file.copy(mimeType = Dash.MIME)))
        assertEquals(SENT_TABS, detailTabs(file.copy(fromDevice = "a")))
        val torrentTabs = listOf(
            DetailTab.STATUS, DetailTab.FILES, DetailTab.PEERS, DetailTab.TRACKERS, DetailTab.PIECES, DetailTab.SHARING, DetailTab.INFO,
        )
        assertEquals(torrentTabs, detailTabs(torrent))
        assertEquals(torrentTabs, detailTabs(torrent.copy(status = DownloadStatus.SEEDING)))
    }

    @Test
    fun aRunningDownloadHasFourTilesAndTheRestInTheMenu() {
        assertEquals(
            actions(
                listOf(DetailAction.PAUSE, DetailAction.LIMITS, DetailAction.MIRRORS, DetailAction.SEND),
                DetailAction.REFRESH_LINK, DetailAction.RESTART,
            ),
            download(file),
        )
        assertEquals(
            actions(listOf(DetailAction.PAUSE, DetailAction.LIMITS, DetailAction.MIRRORS, DetailAction.REFRESH_LINK), DetailAction.RESTART),
            download(file, paired = false),
        )
        assertEquals(DetailAction.RESUME, download(file.copy(status = DownloadStatus.PAUSED)).tiles.first())
    }

    @Test
    fun aRecordingIsStoppedInsteadOfPaused() = assertEquals(
        actions(listOf(DetailAction.STOP_RECORDING, DetailAction.LIMITS, DetailAction.RESTART, DetailAction.SEND), DetailAction.REFRESH_LINK),
        download(stream, recording = true),
    )

    @Test
    fun aStreamWithFailedPartsIsTriedAgainOrMergedFirst() = assertEquals(
        actions(
            listOf(DetailAction.RETRY_FAILED_PARTS, DetailAction.MERGE, DetailAction.REFRESH_LINK, DetailAction.LIMITS),
            DetailAction.RESTART, DetailAction.SEND,
        ),
        download(stream.copy(status = DownloadStatus.REVIEW)),
    )

    @Test
    fun anExpiredLinkIsRenewedFirst() {
        val failed = file.copy(status = DownloadStatus.FAILED, errorKind = ErrorKind.LINK_EXPIRED)
        assertEquals(
            actions(
                listOf(DetailAction.REFRESH_LINK, DetailAction.RETRY, DetailAction.LIMITS, DetailAction.RESTART),
                DetailAction.DIAGNOSE, DetailAction.MIRRORS, DetailAction.SEND,
            ),
            download(failed),
        )
        assertEquals(DetailAction.RETRY, download(failed.copy(errorKind = ErrorKind.NETWORK)).tiles.first())
    }

    @Test
    fun aFinishedFileIsOpenedFirst() {
        val done = file.copy(status = DownloadStatus.COMPLETED, fileRef = "/a.iso")
        assertEquals(
            actions(listOf(DetailAction.OPEN, DetailAction.VERIFY, DetailAction.RESTART, DetailAction.SEND), DetailAction.COPY_LINK),
            download(done),
        )
        assertEquals(
            actions(emptyList(), DetailAction.VERIFY, DetailAction.SEND, DetailAction.COPY_LINK),
            download(done, missing = true),
        )
        assertEquals(
            actions(listOf(DetailAction.OPEN, DetailAction.VERIFY, DetailAction.SEND)),
            download(done.copy(fromDevice = "a")),
        )
    }

    @Test
    fun aTorrentKeepsEveryActionWhileItDownloadsAndIsShared() {
        assertEquals(
            actions(
                listOf(DetailAction.PAUSE, DetailAction.TORRENT_LIMITS, DetailAction.RECHECK, DetailAction.SEND),
                DetailAction.REANNOUNCE, DetailAction.FORCE_START, DetailAction.IN_ORDER, DetailAction.SHARE_LIMITS, DetailAction.RENAME,
                DetailAction.MOVE, DetailAction.COPY_MAGNET,
            ),
            torrentActions(torrent, missing = false, paired = true),
        )
        assertEquals(
            actions(
                listOf(DetailAction.STOP_SHARING, DetailAction.TORRENT_LIMITS, DetailAction.OPEN, DetailAction.SEND),
                DetailAction.RECHECK, DetailAction.SHOW_IN_FOLDER, DetailAction.REANNOUNCE, DetailAction.SHARE_LIMITS, DetailAction.RENAME,
                DetailAction.MOVE, DetailAction.COPY_MAGNET,
            ),
            torrentActions(torrent.copy(status = DownloadStatus.SEEDING), missing = false, paired = true),
        )
        val missing = torrentActions(torrent.copy(status = DownloadStatus.COMPLETED), missing = true, paired = true)
        assertEquals(emptyList<DetailAction>(), missing.tiles)
        assertFalse(DetailAction.OPEN in missing.menu)
    }

    @Test
    fun sentFilesArePausedSentAgainOrOpened() {
        assertEquals(
            actions(listOf(DetailAction.PAUSE, DetailAction.STOP_SENDING, DetailAction.OPEN, DetailAction.SEND_ELSEWHERE)),
            sendActions(SendState.RUNNING, pick = false, opens = true, others = true),
        )
        assertEquals(
            actions(listOf(DetailAction.SEND_AGAIN, DetailAction.OPEN)),
            sendActions(SendState.FAILED, pick = false, opens = true, others = false),
        )
        assertEquals(
            actions(listOf(DetailAction.PICK_AGAIN)),
            sendActions(SendState.FAILED, pick = true, opens = false, others = true),
        )
        assertEquals(
            actions(listOf(DetailAction.OPEN, DetailAction.SEND_ELSEWHERE)),
            sendActions(SendState.DONE, pick = false, opens = true, others = true),
        )
    }

    @Test
    fun onlyAFileWithAPlaceCanBeOpened() {
        fun sent(place: String) = openable(FfiSentFile("a.jpg", 1uL, 1uL, "DONE", null, place))
        assertEquals(StorageKind.PATH, sent("/storage/a.jpg")?.storageKind)
        assertEquals(StorageKind.SAF, sent("content://media/1")?.storageKind)
        assertNull(sent("held:1"))
    }

    @Test
    fun theBarShowsWhatEachConnectionHas() {
        assertEquals(
            listOf(Fill(0f, 0.25f), Fill(0.75f, 1f)),
            segmentFills(listOf(SegmentState(0, 49, 25), SegmentState(50, 74, 50), SegmentState(75, 99, 100)), 100),
        )
        assertEquals(emptyList<Fill>(), segmentFills(listOf(SegmentState(0, -1, 25)), -1))
    }

    @Test
    fun theBarOfAStreamShowsWhereItsPartsAreMissing() {
        val statuses = listOf(StreamSegmentStatus.DONE, StreamSegmentStatus.MERGED, StreamSegmentStatus.FAILED, StreamSegmentStatus.DONE)
        val parts = statuses.mapIndexed { i, status -> StreamSegmentInfo(i, i * 6.0, 6.0, status, 0, null) }
        assertEquals(listOf(Fill(0f, 0.5f), Fill(0.75f, 1f)), partFills(parts))
        assertEquals(emptyList<Fill>(), partFills(emptyList()))
    }

    @Test
    fun aSourceIsNamedAfterItsHost() {
        assertEquals("example.com", hostOf("https://example.com/a/b.iso?c=d"))
        assertEquals("example.com:8080", hostOf("http://user:secret@example.com:8080/a"))
        assertEquals("example.com", hostOf("https://example.com?a=b"))
    }
}
