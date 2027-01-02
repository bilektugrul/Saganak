package dev.saganak.ui

import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiRefusedFiles
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.core.ffi.FfiTorrentLive
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dev.saganak.core.DownloadController
import dev.saganak.core.addRequestOf
import dev.saganak.core.Logger
import dev.saganak.core.SendState
import dev.saganak.core.entry
import dev.saganak.core.sendState
import dev.saganak.core.sentIdOf
import dev.saganak.data.Prefs
import dev.saganak.core.DeleteMode
import dev.saganak.core.LiveStats
import dev.saganak.core.RefreshResult
import dev.saganak.core.StatsPeriod
import dev.saganak.core.StatsReport
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.LogEntry
import dev.saganak.data.OutputSpec
import dev.saganak.data.ZipItem
import dev.saganak.data.PageLink
import dev.saganak.data.Settings
import dev.saganak.data.SortOrder
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.FileCategory
import dev.saganak.engine.ProbeResult
import dev.saganak.core.StreamInfo
import dev.saganak.core.toReport
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import dev.saganak.engine.StreamChoice
import dev.saganak.engine.Subtitle
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.ResumeSupport
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.getAndUpdate
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject

/** Links to open in the add sheet; those from the browser come with request options and a file name. */
/** [source]: title of the page the links came from (from the browser extension). */
/**
 * A request reaching the add window. [stream]: what was chosen from a stream in the extension (quality, audio tracks, subtitles);
 * [subtitleOptions]: all subtitles found on the page.
 */
data class AddRequest(
    val text: String = "",
    val options: RequestOptions = RequestOptions(),
    val fileName: String? = null,
    val source: String? = null,
    val stream: StreamChoice? = null,
    val subtitleOptions: List<Subtitle> = emptyList(),
    val output: OutputSpec? = null,
    val thumbnail: String? = null,
    val durationMs: Long? = null,
    /** A .torrent file opened or shared from another app. */
    val torrentBytes: ByteArray? = null,
    /** The incoming request these are from; it is accepted once they are added. */
    val requestId: Long? = null,
)

enum class StatusFilter { ALL, ACTIVE, COMPLETED, PAUSED, FAILED, TORRENTS, DELETED }

/** What goes between this device and another. */
enum class Between { SENT, RECEIVED }

data class ListFilter(
    val query: String = "",
    val category: FileCategory? = null,
    val status: StatusFilter = StatusFilter.ALL,
    val between: Between? = null,
)

class MainViewModel(
    val controller: DownloadController,
    val prefs: Prefs,
    val logger: Logger,
) : ViewModel() {

    val settings: StateFlow<Settings> = prefs.settings
    val live: StateFlow<Map<Long, LiveStats>> = controller.live
    val torrentLive: StateFlow<Map<Long, FfiTorrentLive>> = controller.torrentLive
    val all: StateFlow<List<DownloadItem>> = controller.items
    val deleted: StateFlow<List<DownloadItem>> = controller.deleted
    val requests: StateFlow<List<FfiRequest>> = controller.requests
    /** The downloads and the files sent to devices, which have ids below zero. */
    val listed: StateFlow<List<DownloadItem>> = combine(all, controller.sent, controller.sending) { items, sent, sending ->
        items + sent.filter { it.offer != null }.map { it.entry(sending[it.id]) }
    }.stateIn(viewModelScope, SharingStarted.Eagerly, all.value)

    val filter = MutableStateFlow(ListFilter())
    val selection = MutableStateFlow<Set<Long>>(emptySet())

    /** Requests from outside the screen, such as keyboard shortcuts, that change the main screen's own state. */
    enum class Command { DELETE_SELECTION, SEARCH }

    val commands = MutableSharedFlow<Command>(extraBufferCapacity = 8)

    init {
        viewModelScope.launch {
            combine(listed, deleted, filter) { items, gone, f -> if (f.status == StatusFilter.DELETED) gone else items }.collect { items ->
                val ids = items.mapTo(HashSet()) { it.id }
                selection.update { current -> if (current.all { it in ids }) current else current.filterTo(HashSet()) { it in ids } }
            }
        }
    }

    init {
        viewModelScope.launch {
            settings.map { it.updateChannel }.distinctUntilChanged().drop(1).collect { controller.forgetUpdate() }
        }
    }

    /** Text from sharing/clipboard/browser to open in the add sheet. */
    val addRequest = MutableStateFlow<AddRequest?>(null)
    val torrentQueue = TorrentQueue(controller, addRequest, viewModelScope)

    private val _filesToSend = MutableStateFlow<FilesToSend?>(null)
    /** Files a device is being chosen for. */
    val filesToSend: StateFlow<FilesToSend?> = _filesToSend.asStateFlow()

    fun askWhereTo(request: FilesToSend) {
        _filesToSend.getAndUpdate { request }?.close?.invoke()
    }

    /** The files of finished downloads. */
    fun askWhereTo(items: List<DownloadItem>, onSent: () -> Unit = {}) {
        val ids = items.map { it.id }
        askWhereTo(FilesToSend(items.map { FileToSend(it.fileName, it.totalBytes.coerceAtLeast(0)) }, onSent = onSent) { controller.sendFilesOf(it, ids) })
    }

    /** Files kept open. */
    fun askWhereTo(files: List<FfiShareFile>, device: String?) = askWhereTo(
        FilesToSend(files.map { FileToSend(it.name, it.size.toLong()) }, device, close = { controller.releaseShared(files) }) { controller.sendFiles(it, files) },
    )

    fun closeSend(request: FilesToSend) {
        if (_filesToSend.compareAndSet(request, null)) request.close()
    }

    /** Offers the files to each device by itself; [done] gets those that took them and the first that didn't. */
    fun sendFiles(
        request: FilesToSend, devices: List<FfiDevice>,
        done: suspend (List<FfiDevice>, Pair<FfiDevice, FfiRefusedFiles>?) -> Unit,
    ) {
        viewModelScope.launch {
            val answers = devices.map { it to request.send(it.id) }
            val refused = answers.firstNotNullOfOrNull { (device, why) -> why?.let { device to it } }
            if (refused == null) {
                request.onSent()
                closeSend(request)
            }
            done(answers.filter { it.second == null }.map { it.first }, refused)
        }
    }

    override fun onCleared() {
        _filesToSend.value?.let(::closeSend)
    }

    val visible: StateFlow<List<DownloadItem>> = combine(listed, deleted, filter, settings) { live, gone, f, s ->
        val q = f.query.trim()
        val items = if (f.status == StatusFilter.DELETED) gone else live
        items.asSequence()
            .filter { f.category == null || sentIdOf(it.id) == null && it.category == f.category }
            .filter {
                when (f.between) {
                    null -> true
                    Between.SENT -> sentIdOf(it.id) != null
                    Between.RECEIVED -> it.fromDevice != null
                }
            }
            .filter {
                when (f.status) {
                    StatusFilter.ALL, StatusFilter.DELETED -> true
                    StatusFilter.ACTIVE -> it.status.isRunning || it.status.isPending || it.status.isSeeding
                    StatusFilter.COMPLETED -> it.status == DownloadStatus.COMPLETED || it.status == DownloadStatus.SEEDING
                    StatusFilter.PAUSED -> it.status == DownloadStatus.PAUSED
                    // What was cancelled here didn't fail.
                    StatusFilter.FAILED -> it.status == DownloadStatus.FAILED && (sentIdOf(it.id) == null || it.errorKind == null)
                    StatusFilter.TORRENTS -> it.isTorrent
                }
            }
            .filter { q.isEmpty() || it.fileName.contains(q, ignoreCase = true) || it.url.contains(q, ignoreCase = true) }
            .let { seq ->
                when (s.sortOrder) {
                    SortOrder.DATE_DESC -> seq.sortedByDescending { it.deletedAt ?: it.createdAt }
                    SortOrder.DATE_ASC -> seq.sortedBy { it.deletedAt ?: it.createdAt }
                    SortOrder.NAME -> seq.sortedBy { it.fileName.lowercase() }
                    SortOrder.SIZE -> seq.sortedByDescending { it.totalBytes }
                    SortOrder.PROGRESS -> seq.sortedByDescending { it.progress }
                }
            }
            .toList()
            .let { list ->
                val dated = s.sortOrder == SortOrder.DATE_DESC || s.sortOrder == SortOrder.DATE_ASC
                if (s.sortReversed && !dated) list.asReversed() else list
            }
    }.stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    fun updateSettings(transform: (Settings) -> Settings) = prefs.update(transform)

    fun toggleSelection(id: Long) = selection.value.let { selection.value = if (id in it) it - id else it + id }
    fun clearSelection() { selection.value = emptySet() }
    fun selectAll() { selection.value = visible.value.map { it.id }.toSet() }

    /** Onay bekleyen, devam edemeyecek indirmeler. */
    val pauseConfirm = MutableStateFlow<List<Long>?>(null)

    /** Asks for confirmation first for downloads that can't resume and would lose data; pauses the others right away. */
    fun pause(ids: Collection<Long>) {
        ids.mapNotNull(::sentIdOf).forEach(controller::pauseSent)
        val own = ids.filter { sentIdOf(it) == null }
        val lossy = all.value.filter { it.id in own && losesProgressOnPause(it) }.map { it.id }
        controller.pause(own - lossy.toSet())
        if (lossy.isNotEmpty()) pauseConfirm.value = lossy
    }

    fun confirmPause() {
        pauseConfirm.value?.let { controller.pause(it) }
        pauseConfirm.value = null
    }

    /** The torrent whose files are read again once that is confirmed. */
    val recheckConfirm = MutableStateFlow<Long?>(null)

    fun confirmRecheck() {
        recheckConfirm.value?.let { controller.torrents.recheckTorrents(listOf(it)) }
        recheckConfirm.value = null
    }

    private fun losesProgressOnPause(item: DownloadItem): Boolean =
        item.status.isRunning && item.resumeSupport == ResumeSupport.NOT_SUPPORTED &&
            (live.value[item.id]?.downloaded ?: item.downloadedBytes) > 0
    fun resume(ids: Collection<Long>) {
        controller.start()
        ids.mapNotNull(::sentIdOf).forEach(::resumeSent)
        onceReleased(ids.filter { sentIdOf(it) == null }, controller::resume)
    }

    fun forceTorrents(ids: Collection<Long>) = onceReleased(ids) { controller.torrents.forceTorrents(it.toList()) }

    /** Imported torrents that wait for the answer whether their app has let go of them. */
    class Borrowed(val app: String, val ids: List<Long>, val start: (List<Long>) -> Unit)

    val releaseConfirm = MutableStateFlow<Borrowed?>(null)
    /** The answer holds until the app is closed. */
    private var released = false

    private fun borrowed(ids: Collection<Long>): List<DownloadItem> {
        val asked = ids.toSet()
        return all.value.filter { it.id in asked && it.usedOutOfSight }
    }

    private fun release(ids: List<Long>) {
        if (ids.isNotEmpty()) controller.torrents.releaseImported(ids)
    }

    private fun askRelease(items: List<DownloadItem>, start: (List<Long>) -> Unit) {
        val app = items.firstOrNull()?.borrowedFrom ?: return
        releaseConfirm.value = Borrowed(app, items.map { it.id }, start)
    }

    /** Starts the downloads at once, except the torrents another app may still write to: those after a question. */
    private fun onceReleased(ids: Collection<Long>, start: (List<Long>) -> Unit) {
        val held = borrowed(ids)
        if (released) release(held.map { it.id })
        val waiting = if (released) emptySet() else held.map { it.id }.toSet()
        val free = ids.filter { it !in waiting }
        if (free.isNotEmpty()) start(free)
        if (waiting.isNotEmpty()) askRelease(held, start)
    }

    fun confirmRelease() {
        val ask = releaseConfirm.getAndUpdate { null } ?: return
        released = true
        release(ask.ids)
        ask.start(ask.ids)
    }

    val importing = ImportWork(controller, prefs, viewModelScope)

    /** Goes on with files that were paused, and sends those again that couldn't be sent. */
    private fun resumeSent(id: Long) {
        val sent = controller.sent.value.firstOrNull { it.id == id } ?: return
        when (sent.sendState(controller.sending.value[id])) {
            SendState.PAUSED -> controller.resumeSent(id)
            SendState.FAILED, SendState.NOT_SAVED -> if (sent.offer?.pick == false) sendAgain(sent)
            else -> {}
        }
    }

    /** The device files weren't sent to again, and why. */
    val sendRefusals = MutableSharedFlow<Pair<String, FfiRefusedFiles>>(extraBufferCapacity = 8)

    /** Offers what didn't arrive once more. */
    fun sendAgain(sent: FfiSent) {
        viewModelScope.launch { controller.sendAgain(sent.id)?.let { sendRefusals.emit(sent.device to it) } }
    }

    /** Shows only what is sent to devices. */
    fun showSent() { filter.value = ListFilter(between = Between.SENT) }

    /** Downloads whose check was passed in this session. */
    val verified = MutableStateFlow<Set<Long>>(emptySet())

    /** What the detail pages last read, so that they are complete at once when shown again. */
    internal val shownLogs = mutableMapOf<Long, List<LogEntry>>()
    private var shownTorrent: Pair<Long, TorrentDetails>? = null

    internal fun torrentDetails(id: Long): TorrentDetails =
        (shownTorrent?.takeIf { it.first == id } ?: Pair(id, TorrentDetails()).also { shownTorrent = it }).second

    fun applyVerification(id: Long, cookies: String, userAgent: String) {
        verified.value += id
        controller.start()
        viewModelScope.launch { controller.applyVerification(id, cookies, userAgent) }
    }
    fun restart(ids: Collection<Long>) = controller.restart(ids)
    fun parseMirrors(url: String, text: String) = controller.parseMirrors(url, text)
    fun expiredMatch(url: String) = controller.expiredMatch(url)
    fun setMirrors(id: Long, mirrors: List<String>) = controller.setMirrors(id, mirrors)
    val missing: StateFlow<Set<Long>> = controller.missing
    fun checkMissing() = controller.checkMissing()
    fun relocate(id: Long, fileRef: String, saf: Boolean) = controller.relocate(id, fileRef, saf)
    suspend fun streamSegments(id: Long) = controller.streamSegments(id)
    fun retryStreamSegments(id: Long, track: Int, indices: Set<Int>) { controller.start(); controller.retryStreamSegments(id, track, indices) }
    fun mergeStream(id: Long) { controller.start(); controller.mergeStream(id) }
    /** Files sent to devices only leave the list; they are never deleted. */
    fun delete(ids: Collection<Long>, mode: DeleteMode) {
        val sent = ids.mapNotNull(::sentIdOf)
        if (sent.isNotEmpty() && mode != DeleteMode.FILES) controller.removeSent(sent)
        val own = ids.filter { sentIdOf(it) == null }
        if (own.isNotEmpty()) controller.delete(own, mode)
    }
    fun restore(ids: Collection<Long>) = controller.restore(ids)
    fun downloadAgain(ids: Collection<Long>) = controller.downloadAgain(ids)
    fun purge(ids: Collection<Long>) = controller.purge(ids)
    fun emptyDeleted() = controller.emptyDeleted()

    val deleteFailures get() = controller.deleteFailures
    val allDone get() = controller.allDone
    val shareAsks get() = controller.shareAsks
    fun answerShare(answer: String, remember: Boolean) { controller.start(); controller.answerShare(answer, remember) }
    fun postponeShare() = controller.postponeShare()
    val whenDone get() = controller.whenDone
    fun setWhenDone(action: String) = controller.setWhenDone(action)
    fun exportBackup() = controller.exportBackup()
    fun serverRecords() = controller.serverRecords()
    fun forgetServer(host: String?) = controller.forgetServer(host)
    val update get() = controller.update
    /** Whether the notes of the offered update are shown. */
    val updateOpen = MutableStateFlow(false)
    suspend fun checkUpdate(installed: dev.saganak.core.ffi.FfiInstalled) = controller.checkUpdate(installed)
    fun lookForUpdate(installed: dev.saganak.core.ffi.FfiInstalled) = controller.lookForUpdate(installed)
    fun startUpdate(dir: String, installed: dev.saganak.core.ffi.FfiInstalled) = controller.startUpdate(dir, installed)
    fun takeInstall() = controller.takeInstall()
    /** Opens the notes too: they say why Android asks. */
    fun needInstallAccess(path: String) {
        controller.needInstallAccess(path)
        updateOpen.value = true
    }
    fun installAccessGiven() = controller.installAccessGiven()
    fun failUpdate(message: String) = controller.failUpdate(message)
    fun resetUpdate() = controller.resetUpdate()
    fun putOffUpdate() = controller.putOffUpdate()
    fun ignoreUpdate() = controller.ignoreUpdate()
    fun importBackup(text: String) = controller.importBackup(text).onSuccess { prefs.reload() }
    fun pauseAll() = pause(listed.value.filter { it.status.canPause }.map { it.id })
    fun resumeAll() {
        controller.start()
        val held = borrowed(all.value.filter { it.status.canResume }.map { it.id })
        if (released) release(held.map { it.id })
        controller.resumeAll()
        if (!released) askRelease(held, controller::resume)
    }

    suspend fun probe(url: String, options: RequestOptions): ProbeResult =
        controller.probe(url, DownloadItem(url = url, fileName = "", options = options))

    suspend fun probeStream(url: String, options: RequestOptions, choice: StreamChoice = StreamChoice()): StreamInfo? =
        controller.probeStream(url, options, choice)

    suspend fun listZip(url: String, options: RequestOptions): List<ZipItem> = controller.listZip(url, options)

    suspend fun videoPage(url: String, playlist: Boolean) = controller.videoPage(url, playlist)

    fun openList(url: String, cookies: String?) = controller.openList(url, cookies)

    suspend fun outputContainers() = controller.outputContainers()

    suspend fun ytdlpStatus() = controller.ytdlpStatus()

    suspend fun checkYtdlp() = controller.checkYtdlp()

    val ytdlpInstall get() = controller.ytdlpInstall
    val ytdlpChanges get() = controller.ytdlpChanges
    fun startYtdlpInstall() = controller.startYtdlpInstall()
    fun cancelYtdlpInstall() = controller.cancelYtdlpInstall()

    suspend fun uninstallYtdlp() = controller.uninstallYtdlp()

    suspend fun collectLinks(url: String): List<PageLink> = controller.collectLinks(url)

    suspend fun diagnose(url: String, id: Long?) = controller.diagnose(url, id)

    suspend fun testConnection() = controller.testConnection()

    /** The link collector's page while it is open. */
    val collecting = MutableStateFlow<String?>(null)

    /** [requestId] is the incoming request the items are from. */
    fun enqueue(items: List<DownloadItem>, requestId: Long? = null) {
        viewModelScope.launch {
            controller.enqueue(items)
            requestId?.let { controller.finishRequest(it) }
        }
    }

    fun finishRequest(id: Long?) {
        if (id != null) viewModelScope.launch { controller.finishRequest(id) }
    }

    /** Opens the add sheet with what an incoming request carries. */
    fun openRequest(id: Long) {
        viewModelScope.launch {
            if (torrentQueue.holds(id)) return@launch
            val message = controller.requestMessage(id) ?: return@launch
            val request = addRequestOf(Json.parseToJsonElement(message).jsonObject)?.copy(requestId = id) ?: return@launch
            torrentQueue.open(TorrentText.split(request) ?: listOf(request))
        }
    }

    suspend fun refreshLink(id: Long, url: String, force: Boolean): RefreshResult = controller.refreshLink(id, url, force)

    suspend fun verifyChecksum(id: Long, type: ChecksumType, expected: String?): String? =
        controller.verifyChecksum(id, type, expected)

    val statsVersion: StateFlow<Long> = controller.statsVersion
    suspend fun stats(period: StatsPeriod, from: java.time.LocalDate?, to: java.time.LocalDate?): StatsReport =
        withContext(Dispatchers.IO) { controller.stats(period.name, from?.toString(), to?.toString()).toReport(period, from, to) }
    fun deleteStatsFile(id: Long) {
        viewModelScope.launch(Dispatchers.IO) { controller.deleteStatsFile(id) }
    }
    fun clearStats() {
        viewModelScope.launch(Dispatchers.IO) { controller.clearStats() }
    }

    /** Renames the queue [from] to [to] with its downloads, then sets its limit. */
    fun renameQueue(from: String, to: String, limit: Int) {
        viewModelScope.launch {
            controller.renameQueue(from, to)
            prefs.reload()
            prefs.update { st -> st.copy(queues = st.queues.map { if (it.name == to) it.copy(maxConcurrent = limit) else it }) }
        }
    }

    fun deleteQueue(name: String) {
        viewModelScope.launch {
            controller.deleteQueue(name)
            prefs.reload()
        }
    }

    fun setSpeedLimit(id: Long, bytesPerSecond: Long) = controller.setSpeedLimit(id, bytesPerSecond)
    fun setConnections(id: Long, n: Int) = controller.setConnections(id, n)
}
