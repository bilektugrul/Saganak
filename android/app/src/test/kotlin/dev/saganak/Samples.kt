package dev.saganak

import dev.saganak.core.DownloadController
import dev.saganak.core.LiveStats
import dev.saganak.core.StreamConnection
import dev.saganak.core.ThreadState
import dev.saganak.core.ThreadStats
import dev.saganak.core.UpdateOffer
import dev.saganak.core.ffi.Core
import dev.saganak.core.ffi.FfiBucket
import dev.saganak.core.ffi.FfiBuild
import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiDeviceKind
import dev.saganak.core.ffi.FfiFileRow
import dev.saganak.core.ffi.FfiInstalled
import dev.saganak.core.ffi.FfiNoteBlock
import dev.saganak.core.ffi.FfiNoteKind
import dev.saganak.core.ffi.FfiNoteRun
import dev.saganak.core.ffi.FfiPeer
import dev.saganak.core.ffi.FfiPieces
import dev.saganak.core.ffi.FfiProbe
import dev.saganak.core.ffi.FfiRelease
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiRequestLinks
import dev.saganak.core.ffi.FfiRequestOptions
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiSentFile
import dev.saganak.core.ffi.FfiSentOffer
import dev.saganak.core.ffi.FfiShare
import dev.saganak.core.ffi.FfiShareLimits
import dev.saganak.core.ffi.FfiSharing
import dev.saganak.core.ffi.FfiStatsReport
import dev.saganak.core.ffi.FfiStreamSegment
import dev.saganak.core.ffi.FfiStreamSource
import dev.saganak.core.ffi.FfiStreamTrack
import dev.saganak.core.ffi.FfiTorrentFileRow
import dev.saganak.core.ffi.FfiTorrentGeneral
import dev.saganak.core.ffi.FfiTorrentLive
import dev.saganak.core.ffi.FfiTorrentSummary
import dev.saganak.core.ffi.FfiTracker
import dev.saganak.core.ffi.FfiUpdateAnswer
import dev.saganak.core.ffi.FfiVersionNotes
import dev.saganak.core.ffi.UniffiWithHandle
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.engine.Hls
import dev.saganak.engine.SegmentState
import kotlinx.coroutines.flow.MutableStateFlow
import java.util.concurrent.atomic.AtomicLong

private const val MB = 1_000_000L
private const val GB = 1_000 * MB
private const val HOUR = 3_600_000L
private const val DAY = 24 * HOUR

/** 30 December 2026, 09:00 UTC. */
private const val NOW = 1_798_621_200_000L

const val ISO = 1L
const val TORRENT = 5L
const val SENT = 7L
const val STREAM = 10L
const val REVIEW = 11L
const val RECEIVED = 12L
const val SEEDING = 13L
const val SENT_NAME = "tatil-videosu.mp4"

/** The real core, which answers with samples where the screens ask about them. */
class SampleCore(core: Core) : Core(UniffiWithHandle, core.uniffiCloneHandle()) {

    override fun devices() = listOf(
        FfiDevice("a", "Masaüstü", FfiDeviceKind.WINDOWS, NOW, true),
        FfiDevice("b", "Dizüstü", FfiDeviceKind.LINUX, NOW - 2 * DAY, true),
        FfiDevice("c", "Eski telefon", FfiDeviceKind.PHONE, NOW - 40 * DAY, false),
    )

    override fun requests() = listOf(
        request(1, "Firefox", "EXTENSION", "LINKS", "yaz-kampi-programi.pdf", "example.com", 1u),
        request(2, "Masaüstü", "DEVICE", "FILES", "sunum.pptx", "", 3u),
        request(3, "Firefox", "EXTENSION", "TORRENT", "acik-kaynak-film", "example.org", 1u, choose = true),
        request(4, "Dizüstü", "DEVICE", "LINKS", "harita-verisi.zip", "example.net", 1u, state = "ACCEPTED"),
    )

    override fun requestLinks(id: Long) = when (id) {
        2L -> FfiRequestLinks(listOf("sunum.pptx", "bütçe.xlsx", "logo.png"), listOf(48_000_000uL, 2_100_000uL, 640_000uL), false)
        else -> FfiRequestLinks(listOf("yaz-kampi-programi.pdf"), emptyList(), false)
    }

    override fun sent() = listOf(
        FfiSent(SENT, "a", "Masaüstü", NOW, SENT_NAME, "ACCEPTED", 0u, null, offer(3u, 4_000, 1_000)),
        FfiSent(8, "b", "Dizüstü", NOW - 9 * DAY, "fotograflar.zip", "DONE", 0u, null, offer(1u, 820, 820)),
    )

    override fun sentFiles(id: Long) = listOf(
        FfiSentFile(SENT_NAME, 3_200_000_000uL, 1_000_000_000uL, "RUNNING", null, "/storage/emulated/0/DCIM/$SENT_NAME"),
        FfiSentFile("plaj.jpg", 6_000_000uL, 0uL, "WAITING", null, "/storage/emulated/0/DCIM/plaj.jpg"),
        FfiSentFile("gun-batimi.mov", 794_000_000uL, 0uL, "WAITING", null, "/storage/emulated/0/DCIM/gun-batimi.mov"),
    )

    override fun stats(period: String, from: String?, to: String?) = FfiStatsReport(
        unit = "DAY",
        buckets = List(7) { FfiBucket(NOW - (6 - it) * DAY - 9 * HOUR, (4 + it * 5 % 9) * GB, (1 + it * 3 % 5) * GB) },
        bytes = 52 * GB, uploaded = 21 * GB, ratioPercent = 40, completed = 64, failed = 3,
        averageSpeed = 31 * MB, peakSpeed = 94 * MB, activeMs = 5 * HOUR,
        busiestDay = "2026-12-28", busiestDayBytes = 12 * GB,
        domains = listOf(FfiShare("example.com", 24 * GB, 31), FfiShare("devices", 16 * GB, 12), FfiShare("example.org", 5 * GB, 8)),
        categories = listOf(FfiShare("VIDEO", 30 * GB, 22), FfiShare("ARCHIVE", 14 * GB, 9), FfiShare("DOCUMENT", GB, 33)),
        largest = FfiFileRow(1, "ubuntu-26.04-desktop-amd64.iso", "example.com", "ARCHIVE", 5_800 * MB, 240_000, NOW - DAY),
        fastest = FfiFileRow(2, "belgesel-bolum-1.mp4", "example.org", "VIDEO", 1_400 * MB, 15_000, NOW - 2 * DAY),
        allTimeBytes = 1_840 * GB, allTimeUploaded = 610 * GB, allTimeRatioPercent = 33, allTimeFiles = 2_117, firstRecord = NOW - 300 * DAY,
    )

    override suspend fun probe(url: String, options: FfiRequestOptions) =
        FfiProbe(url, 842 * MB, "SUPPORTED", "harita-verisi.zip", "application/zip", null, null, null, null, false, null)

    override suspend fun checkUpdate(installed: FfiInstalled) = FfiUpdateAnswer(null, emptyList(), null, false, null)

    override fun torrentGeneral(id: Long) =
        FfiTorrentGeneral(1_900_000_000uL, 240_000_000uL, 3_000_000uL, 38, 21, 17, 100u, 412, 57, 900_000, 0, torrentPieces(id))

    override fun torrentPieces(id: Long) =
        FfiPieces(ByteArray(100) { if (id == SEEDING || it < 55) -1 else if (it % 3 == 0) 0x3c else 0 }, 800u, listOf(470u, 471u, 512u), 342u)

    override fun torrentFiles(id: Long) = listOf(
        FfiTorrentFileRow(0u, "acik-kaynak-film/film-2160p.mkv", 3_000_000_000uL, "NORMAL", false),
        FfiTorrentFileRow(1u, "acik-kaynak-film/altyazi/tr.srt", 90_000uL, "HIGH", true),
        FfiTorrentFileRow(2u, "acik-kaynak-film/altyazi/en.srt", 84_000uL, "SKIP", false),
    )

    override fun torrentFileProgress(id: Long) = listOf(1_810_000_000uL, 90_000uL, 0uL)

    override fun torrentTrackers(id: Long) = listOf(
        FfiTracker(0u, "https://tracker.example.org/announce", "WORKING", null, 412, 57, NOW),
        FfiTracker(1u, "udp://tracker.example.net:1337/announce", "FAILED", "Zaman aşımı", -1, -1, 0),
    )

    override fun torrentPeers(id: Long) = List(6) {
        FfiPeer("203.0.113.${10 + it}:51413", listOf("qBittorrent 5.1", "Transmission 4.0", null)[it % 3], it % 2 == 0, (9_000_000 - it * 1_300_000).toULong(), (it * 40_000).toULong(), 210_000_000uL, 4_000_000uL, (800 - it * 60).toUInt(), listOf("DE", "TR", null)[it % 3], listOf("Almanya", "Türkiye", null)[it % 3], "TCP", it % 2 == 0)
    }

    override fun torrentSharing(id: Long) = FfiSharing(
        uploaded = 240_000_000uL, ratioPercent = 13u, seedingMs = (5 * HOUR).toULong(), timeLeftMs = -1, stopped = null, choice = "GLOBAL",
        limits = FfiShareLimits(-1, -1, -1, -1, "PAUSE", false), uploadLimit = 0uL, peerLimit = 100u, forceStart = false,
    )

    override suspend fun streamSegments(id: Long) = listOf(
        track(audio = false) { if (id == REVIEW && it in 40..42) "FAILED" else if (id == REVIEW || it < 60) "DONE" else if (it < 64) "DOWNLOADING" else "PENDING" },
        track(audio = true) { if (id == REVIEW || it < 72) "DONE" else "PENDING" },
    )

    private fun track(audio: Boolean, status: (Int) -> String): FfiStreamTrack {
        val segments = List(100) {
            val now = status(it)
            val here = now == "DONE"
            FfiStreamSegment(
                it, it * 6.0, 6.0, now, if (here) 2 * MB else 0, if (now == "FAILED") "404" else null, if (here) "cdn.example.com" else null,
            )
        }
        val here = segments.count { it.status == "DONE" }
        return FfiStreamTrack(
            audio, null, if (audio) "tr" else null, segments, listOf(FfiStreamSource("cdn.example.com", here, here * 2 * MB, 2, 0, 0, null, 0, 6, 0)),
        )
    }

    private fun offer(files: UInt, size: Int, done: Int) =
        FfiSentOffer(files, (size * MB).toULong(), (done * MB).toULong(), paused = false, failed = false, held = false, pick = false, onHold = false)

    private fun request(
        id: Long, sender: String, from: String, kind: String, title: String, hosts: String, items: UInt, choose: Boolean = false, state: String = "WAITING",
    ) = FfiRequest(
        id, sender, from, NOW - id * 60_000, if (state == "WAITING") null else NOW, state, kind, title, hosts, items,
        cookies = false, choose = choose, local = from == "DEVICE",
    )
}

/** Puts [core] in the place of the real one, whose look for updates doesn't count any more. */
fun DownloadController.use(core: SampleCore) {
    field("core").set(this, core)
    (field("updateRound").get(this) as AtomicLong).incrementAndGet()
    forgetUpdate()
    requestsChanged()
    devicesChanged()
}

/** What the core tells by itself, with [more] in the list; putting it in place again changes nothing. */
fun DownloadController.showSamples(core: SampleCore, more: DownloadItem? = null) {
    val items = items() + listOfNotNull(more)
    set("_items", items)
    set("_live", mapOf(ISO to liveIso(), STREAM to liveStream(), RECEIVED to liveReceived()).filterKeys { id -> items.any { it.id == id } })
    set("_torrentLive", mapOf(TORRENT to liveTorrent(TORRENT), SEEDING to liveTorrent(SEEDING)).filterKeys { id -> items.any { it.id == id } })
    set("_requests", core.requests())
    set("_devices", core.devices())
    set("_sent", core.sent())
    set("_sending", mapOf(SENT to FfiSending(SENT, 1_000_000_000uL, 4_000_000_000uL, 83_000_000uL, true)))
}

fun DownloadController.offerUpdate() = set(
    "_update",
    UpdateOffer(
        FfiRelease("sample", "0.9.0", "https://example.com", "saganak.apk", "https://example.com/saganak.apk", 33_600_000uL, null, FfiBuild(2_000u, "9e8f954d")),
        listOf(
            FfiVersionNotes(
                "9e8f954d",
                listOf(
                    note(FfiNoteKind.HEADING, "Added"),
                    note(FfiNoteKind.ITEM, "send files between devices from the share menu"),
                    note(FfiNoteKind.HEADING, "Fixed"),
                    note(FfiNoteKind.ITEM, "keep the desktop shortcut in its place"),
                ),
            ),
        ),
        2,
    ),
)

/** A small .torrent file with two files. */
fun torrentFile(): ByteArray {
    val piece = 4 * 1024 * 1024
    val sizes = listOf("film-2160p.mkv" to 3_000 * MB, "tr.srt" to 90_000L)
    val pieces = ((sizes.sumOf { it.second } + piece - 1) / piece).toInt()
    val files = sizes.joinToString("") { (name, size) -> "d6:lengthi${size}e4:pathl${name.length}:${name}ee" }
    val name = "acik-kaynak-film"
    val head = "d8:announce36:https://tracker.example.org/announce4:infod5:filesl${files}e4:name${name.length}:${name}12:piece lengthi${piece}e6:pieces${pieces * 20}:"
    return head.toByteArray() + ByteArray(pieces * 20) { it.toByte() } + "ee".toByteArray()
}

private fun note(kind: FfiNoteKind, text: String) = FfiNoteBlock(kind, 0u, listOf(FfiNoteRun(text, false, false, false, null)))

private fun items() = listOf(
    item(ISO, "ubuntu-26.04-desktop-amd64.iso", 5_800, 2_300, DownloadStatus.DOWNLOADING),
    item(2, "podcast-142.mp3", 84, 84, DownloadStatus.COMPLETED),
    item(3, "proje-dosyalari.zip", 640, 210, DownloadStatus.PAUSED),
    item(TORRENT, "acik-kaynak-film", 3_000, 1_810, DownloadStatus.DOWNLOADING).copy(torrent = summary()),
    item(6, "sunum.pdf", 12, 0, DownloadStatus.QUEUED),
)

fun streamItem(id: Long, status: DownloadStatus) =
    item(id, "belgesel-bolum-2.mp4", 400, if (status == DownloadStatus.REVIEW) 394 else 264, status).copy(mimeType = Hls.MIME, connections = 4)

fun failedItem() = item(20, "harita-verisi.zip", 800, 300, DownloadStatus.FAILED).copy(
    errorKind = ErrorKind.LINK_EXPIRED, errorMessage = "HTTP 403 Forbidden", segments = parts(800, 300),
)

fun finishedItem() = item(21, "ubuntu-26.04-desktop-arm64.iso", 5_200, 5_200, DownloadStatus.COMPLETED).copy(
    finishedAt = NOW, fileRef = "/storage/emulated/0/Download/ubuntu-26.04-desktop-arm64.iso",
)

fun receivedItem() = item(RECEIVED, "sunum-kaydi-cok-uzun-bir-dosya-adi-ile-2026-12-30-tam-surum.mp4", 1_200, 480, DownloadStatus.DOWNLOADING).copy(fromDevice = "a")

fun seedingItem() = item(SEEDING, "acik-kaynak-oyun", 3_000, 3_000, DownloadStatus.SEEDING).copy(torrent = summary(), finishedAt = NOW)

/** Four equal parts, each with as much of it here. */
private fun parts(total: Int, done: Int) = segments(total, done).joinToString(";") { it.encode() }

private fun segments(total: Int, done: Int): List<SegmentState> {
    val part = total * MB / 4
    return List(4) { SegmentState(it * part, (it + 1) * part - 1, it * part + done * MB / 4) }
}

private fun item(id: Long, name: String, total: Int, done: Int, status: DownloadStatus) = DownloadItem(
    id = id, url = "https://example.com/$name", fileName = name, totalBytes = total * MB, downloadedBytes = done * MB, status = status,
    createdAt = NOW - id * 60_000, activeMs = done * 40L,
)

private fun summary() = FfiTorrentSummary(
    "0123456789abcdef0123456789abcdef01234567", "acik-kaynak-film", false, 800u, 4_194_304u, 3u, null, "ORIGINAL", null, null, false, "Açık kaynak film", false, false,
)

private fun liveIso(): LiveStats {
    val part = 725 * MB
    val threads = List(8) {
        val start = it * part
        ThreadStats(SegmentState(start, start + part - 1, start + (180 + it * 30) * MB), (2 + it % 3) * MB, if (it == 5) ThreadState.CONNECTING else ThreadState.RECEIVING, worker = it)
    }
    return LiveStats(2_300 * MB, 5_800 * MB, 24 * MB, 146, 8, threads.map { it.segment }, List(60) { 20 * MB + it % 7 * MB }, threads, average = 22 * MB, activeMs = 92_000)
}

private fun liveReceived(): LiveStats {
    val threads = segments(1_200, 480).mapIndexed { i, s -> ThreadStats(s, 15 * MB, ThreadState.RECEIVING, worker = i) }
    return LiveStats(480 * MB, 1_200 * MB, 60 * MB, 12, 4, threads.map { it.segment }, List(60) { 55 * MB + it % 5 * MB }, threads, average = 58 * MB, activeMs = 8_000)
}

private fun liveStream() = LiveStats(
    264 * MB, 400 * MB, 9 * MB, 15, 4, emptyList(), List(60) { 8 * MB + it % 4 * MB },
    threads = listOf(
        ThreadStats(SegmentState(0, 200 * MB - 1, 120 * MB), 9 * MB, ThreadState.RECEIVING),
        ThreadStats(SegmentState(0, 200 * MB - 1, 144 * MB), 0, ThreadState.IDLE),
    ),
    average = 8 * MB, activeMs = 33_000,
    streamConnections = List(4) { StreamConnection(0, 61 + it, 100, (it + 1) * 400_000L, 2 * MB, if (it == 3) 0 else 3 * MB, if (it == 3) ThreadState.CONNECTING else ThreadState.RECEIVING, 15) },
    trackParts = listOf(60 to 100, 72 to 100),
)

private fun liveTorrent(id: Long) = FfiTorrentLive(
    id, 38_000_000uL, 1_200_000uL, 240_000_000uL, 13u, 38u, 21u, ByteArray(64) { if (it < 38) -1 else (it * 3).toByte() }, false, null, -1,
)

private fun DownloadController.field(name: String) = DownloadController::class.java.getDeclaredField(name).apply { isAccessible = true }

@Suppress("UNCHECKED_CAST")
private fun DownloadController.set(name: String, value: Any) {
    (field(name).get(this) as MutableStateFlow<Any>).value = value
}
