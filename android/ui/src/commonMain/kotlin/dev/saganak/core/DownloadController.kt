package dev.saganak.core

import dev.saganak.core.ffi.FfiAccepted
import dev.saganak.core.ffi.FfiAcceptHow
import dev.saganak.core.ffi.DeviceFinder
import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiFound
import dev.saganak.core.ffi.FfiInstalled
import dev.saganak.core.ffi.FfiLastImport
import dev.saganak.core.ffi.FfiPairView
import dev.saganak.core.ffi.FfiRefusedFiles
import dev.saganak.core.ffi.FfiUndo
import dev.saganak.core.ffi.ImportDraft
import dev.saganak.core.ffi.ImportFiles
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.ffi.FfiSentFile
import dev.saganak.core.ffi.FfiShareFile
import dev.saganak.core.ffi.FfiListPicker
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiRequestLinks
import dev.saganak.core.ffi.FfiServerRecord
import dev.saganak.core.ffi.FfiUpdateAnswer
import dev.saganak.core.ffi.FfiDiagnosis
import dev.saganak.core.ffi.Core
import dev.saganak.core.ffi.CoreInterface
import dev.saganak.core.ffi.FfiTorrentLive
import dev.saganak.core.ffi.CoreConfig
import dev.saganak.core.ffi.CoreException
import dev.saganak.core.ffi.FfiDownload
import dev.saganak.core.ffi.FfiLive
import dev.saganak.core.ffi.FfiLogFilter
import dev.saganak.core.ffi.FfiStatsReport
import dev.saganak.core.ffi.Host
import dev.saganak.core.ffi.InstallProgress
import dev.saganak.core.ffi.Listener
import dev.saganak.data.DownloadItem
import dev.saganak.data.ZipItem
import dev.saganak.data.PageLink
import dev.saganak.engine.FileCategory
import dev.saganak.data.DownloadStatus
import dev.saganak.data.NetType
import dev.saganak.data.Settings
import dev.saganak.data.SettingsSource
import dev.saganak.engine.ChecksumType
import dev.saganak.engine.DownloadError
import dev.saganak.engine.ProbeResult
import dev.saganak.engine.RequestOptions
import dev.saganak.engine.StreamChoice
import dev.saganak.resources.Res
import dev.saganak.resources.update_download_failed
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicLong

/**
 * The Rust download service: the queue, downloads, streams, settings, log and statistics live there. This class
 * keeps the screens' view of it and passes their commands on.
 */
class DownloadController private constructor() : Listener, SettingsSource {

    private lateinit var core: Core
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _items = MutableStateFlow<List<DownloadItem>>(emptyList())
    val items: StateFlow<List<DownloadItem>> = _items.asStateFlow()

    private val _deleted = MutableStateFlow<List<DownloadItem>>(emptyList())
    /** The downloads in Deleted, the most recently deleted first. */
    val deleted: StateFlow<List<DownloadItem>> = _deleted.asStateFlow()

    private val _requests = MutableStateFlow<List<FfiRequest>>(emptyList())
    /** The incoming requests, waiting and answered, newest first. */
    val requests: StateFlow<List<FfiRequest>> = _requests.asStateFlow()

    private val _devices = MutableStateFlow<List<FfiDevice>>(emptyList())
    /** The paired devices. */
    val devices: StateFlow<List<FfiDevice>> = _devices.asStateFlow()

    private val _pairing = MutableStateFlow<FfiPairView>(FfiPairView.Idle)
    /** How far a pairing is. */
    val pairing: StateFlow<FfiPairView> = _pairing.asStateFlow()

    private val _findable = MutableStateFlow(false)
    /** Whether other devices can find this one now. */
    val findable: StateFlow<Boolean> = _findable.asStateFlow()

    private val _sent = MutableStateFlow<List<FfiSent>>(emptyList())
    /** What was sent to paired devices, newest first. */
    val sent: StateFlow<List<FfiSent>> = _sent.asStateFlow()
    private val _sending = MutableStateFlow<Map<Long, FfiSending>>(emptyMap())
    /** The files going to paired devices now, by the ids of [sent]. */
    val sending: StateFlow<Map<Long, FfiSending>> = _sending.asStateFlow()
    private val _offersOpen = MutableStateFlow(false)
    /** Whether files are offered to a device that hasn't fetched them all. */
    val offersOpen: StateFlow<Boolean> = _offersOpen.asStateFlow()

    private val _live = MutableStateFlow<Map<Long, LiveStats>>(emptyMap())
    val live: StateFlow<Map<Long, LiveStats>> = _live.asStateFlow()

    private val _torrentLive = MutableStateFlow<Map<Long, FfiTorrentLive>>(emptyMap())
    /** Torrents' live figures: peers, upload speed, why they wait and their piece strip. */
    val torrentLive: StateFlow<Map<Long, FfiTorrentLive>> = _torrentLive.asStateFlow()

    private val _holds = MutableStateFlow<Map<Long, List<String>>>(emptyMap())
    /** What keeps waiting downloads and shares from running: `OFFLINE`, or the networks (`NetColumn` names) their rule stops. */
    val holds: StateFlow<Map<Long, List<String>>> = _holds.asStateFlow()

    /** Downloads running or waiting their turn; the process is kept alive while there are any. */
    private val _activeIds = MutableStateFlow<Set<Long>>(emptySet())
    val activeIds: StateFlow<Set<Long>> = _activeIds.asStateFlow()

    private val _deleteFailures = MutableSharedFlow<List<String>>(extraBufferCapacity = 4)
    /** Files a delete left behind, usually for lack of storage access. */
    val deleteFailures: SharedFlow<List<String>> = _deleteFailures
    private val _allDone = MutableSharedFlow<String>(extraBufferCapacity = 1)
    /** The finish action that came due once every download ended. */
    val allDone: SharedFlow<String> = _allDone
    private val _shareAsks = MutableStateFlow<Set<Long>>(emptySet())
    /** Finished torrents the user hasn't yet said whether to share. */
    val shareAsks: StateFlow<Set<Long>> = _shareAsks.asStateFlow()
    private val _whenDone = MutableStateFlow("NOTHING")
    val whenDone: StateFlow<String> = _whenDone

    private val _update = MutableStateFlow<UpdateOffer?>(null)
    /** Counts the looks for updates, so that only the answer of the last one counts. */
    private val updateRound = AtomicLong()
    /** A newer release or build with an APK, once a check found one. */
    val update: StateFlow<UpdateOffer?> = _update.asStateFlow()
    private var updateJob: Job? = null
    /** The offer the user put off; it comes back with the next start of the app. */
    @Volatile private var putOff: String? = null
    /** When the next look nobody asked for is due. */
    @Volatile private var nextLook = 0L

    /** What the chosen channel has that is newer than [installed]; the failure when the check could not be made. */
    suspend fun checkUpdate(installed: FfiInstalled): Result<FfiUpdateAnswer> {
        putOff = null
        nextLook = System.currentTimeMillis() + LOOK_AGAIN
        return look(installed, quiet = false)
    }

    /** Looks for an update once in a while; only a new offer is shown. */
    @Synchronized
    fun lookForUpdate(installed: FfiInstalled) {
        if (_update.value?.replaceable == false) return
        val now = System.currentTimeMillis()
        // A clock that was set back must not put the next look off for long.
        if (now < nextLook && nextLook - now <= LOOK_EVERY) return
        nextLook = now + LOOK_AGAIN
        scope.launch { look(installed, quiet = true).onSuccess { nextLook = now + LOOK_EVERY } }
    }

    private suspend fun look(installed: FfiInstalled, quiet: Boolean): Result<FfiUpdateAnswer> {
        val round = updateRound.incrementAndGet()
        return runCatching { core.checkUpdate(installed) }.readable().onSuccess { if (updateRound.get() == round) showUpdate(it, quiet) }
    }

    /** The same offer found again stays as far as it is, and keeps its notes when they can't be read any more. */
    @Synchronized
    private fun showUpdate(answer: FfiUpdateAnswer, quiet: Boolean) {
        val release = answer.offer
        val shown = _update.value
        if (release != null && shown != null && shown.release.id == release.id) {
            if (answer.notes.isNotEmpty() || shown.notes.isEmpty()) {
                _update.update { it?.copy(release = release, notes = answer.notes, changes = answer.changes?.toInt()) }
            }
            return
        }
        val unwanted = answer.ignored || answer.changes == 0u || release?.id == putOff
        if (quiet && (release == null || unwanted || shown?.replaceable == false)) return
        dropUpdate()
        if (release != null) _update.value = UpdateOffer(release, answer.notes, answer.changes?.toInt())
    }

    /** Takes the offer away and ends its download. */
    private fun dropUpdate() {
        updateJob?.cancel()
        _update.value = null
    }

    private fun setStage(id: String, stage: UpdateStage) =
        _update.update { if (it != null && it.release.id == id) it.copy(stage = stage) else it }

    /** Downloads the offered APK into [dir]; the offer's stage tells how it goes. */
    @Synchronized
    fun startUpdate(dir: String, installed: FfiInstalled) {
        if (updateJob?.isActive == true) return
        val release = _update.value?.release ?: return
        setStage(release.id, UpdateStage.Downloading(0))
        val progress = object : InstallProgress {
            override fun progress(done: ULong, total: ULong) {
                val percent = if (total == 0uL) 0 else (done.toDouble() * 100 / total.toDouble()).toInt().coerceIn(0, 100)
                _update.update {
                    if (it != null && it.release.id == release.id && it.stage is UpdateStage.Downloading) it.copy(stage = UpdateStage.Downloading(percent)) else it
                }
            }
        }
        updateJob = scope.launch {
            try {
                val path = core.downloadUpdate(release, dir, progress)
                setStage(release.id, UpdateStage.Ready(path, opens = true))
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                val shown = if (e is CoreException) e.toError() else e
                setStage(release.id, UpdateStage.Failed(str(Res.string.update_download_failed, shown.message ?: "")))
                // A newer build may have taken its place.
                if (release.build != null) scope.launch { look(installed, quiet = false) }
            }
        }
    }

    /** The downloaded APK when the installer still has to be shown by itself; hands it out once. */
    @Synchronized
    fun takeInstall(): String? {
        val offer = _update.value ?: return null
        val ready = offer.stage as? UpdateStage.Ready ?: return null
        if (!ready.opens) return null
        setStage(offer.release.id, ready.copy(opens = false))
        return ready.path
    }

    /** Waits until Android lets the app install the APK at [path]. */
    fun needInstallAccess(path: String) = _update.update { it?.copy(stage = UpdateStage.Allow(path)) }

    /** Goes on with the installation that waited for Android's permission. */
    fun installAccessGiven() = _update.update {
        val stage = it?.stage
        if (it != null && stage is UpdateStage.Allow) it.copy(stage = UpdateStage.Ready(stage.path, opens = true)) else it
    }

    fun failUpdate(message: String) = _update.update { it?.copy(stage = UpdateStage.Failed(message)) }

    fun resetUpdate() = _update.update { it?.copy(stage = UpdateStage.Idle) }

    @Synchronized
    fun putOffUpdate() {
        putOff = _update.value?.release?.id
        dropUpdate()
    }

    /** Takes the offer away for good; only a look the user makes finds it again. */
    @Synchronized
    fun ignoreUpdate() {
        val id = _update.value?.release?.id ?: return
        core.ignoreUpdate(id)
        dropUpdate()
    }

    /** Forgets what the other channel offered. */
    @Synchronized
    fun forgetUpdate() {
        putOff = null
        nextLook = 0
        dropUpdate()
    }

    fun exportBackup(): String = core.exportBackup()

    fun serverRecords(): List<FfiServerRecord> = core.serverRecords()

    fun forgetServer(host: String?) = core.forgetServer(host)

    /** Downloads added, or the reason the file was refused. */
    fun importBackup(text: String): Result<Int> = runCatching { core.importBackup(text).toInt() }

    suspend fun importTorrents(app: String, files: ImportFiles): ImportDraft = withContext(Dispatchers.IO) { core.importTorrents(app, files) }

    /** The draft, or the reason the file can't be read. */
    suspend fun importFile(name: String, bytes: ByteArray): Result<ImportDraft> =
        withContext(Dispatchers.IO) { runCatching { core.importFile(name, bytes) } }

    suspend fun lastImport(): FfiLastImport? = withContext(Dispatchers.IO) { core.lastImport() }

    /** Null when there is nothing to undo or an import is running. */
    suspend fun undoImport(): FfiUndo? = withContext(Dispatchers.IO) { core.undoImport() }

    fun setWhenDone(action: String) {
        _whenDone.value = action
        core.setWhenDone(action)
    }

    private val _logVersion = MutableStateFlow(0L)
    val logVersion: StateFlow<Long> = _logVersion.asStateFlow()

    private val _statsVersion = MutableStateFlow(0L)
    val statsVersion: StateFlow<Long> = _statsVersion.asStateFlow()

    private val _missing = MutableStateFlow<Set<Long>>(emptySet())
    /** Finished downloads whose file was moved or deleted outside the app. */
    val missing: StateFlow<Set<Long>> = _missing.asStateFlow()

    fun get(id: Long): DownloadItem? = _items.value.firstOrNull { it.id == id }

    fun checkMissing() {
        scope.launch { _missing.value = core.missingFiles().toSet() }
    }

    fun relocate(id: Long, fileRef: String, saf: Boolean): Boolean {
        val moved = core.relocate(id, fileRef, saf)
        if (moved) _missing.update { it - id }
        return moved
    }

    private fun publish(list: List<DownloadItem>) {
        _items.value = list
        _activeIds.value = list.filter { it.status.isRunning || it.status.isSeeding || it.status == DownloadStatus.QUEUED }.mapTo(HashSet()) { it.id }
    }

    override fun changed(download: FfiDownload) {
        val item = download.toItem()
        synchronized(this) {
            val list = _items.value
            val index = list.indexOfFirst { it.id == item.id }
            publish(if (index < 0) list + item else list.toMutableList().also { it[index] = item })
        }
        if (item.mayBeHeld || item.id in _holds.value) readHoldsSoon()
    }

    private fun readHoldsSoon() {
        if (::core.isInitialized) scope.launch { readHolds() }
    }

    @Synchronized
    private fun readHolds() {
        _holds.value = _items.value.filter { it.mayBeHeld }.associate { it.id to core.networkHold(it.id) }.filterValues { it.isNotEmpty() }
    }

    override fun networkChanged() {
        readHoldsSoon()
        devicesChanged()
    }

    /** Lets the downloads run on every network until they finish. */
    fun runOnAnyNetwork(ids: Collection<Long>) {
        scope.launch { ids.forEach { core.runOnAnyNetwork(it) } }
    }

    fun followNetworkRules(id: Long) {
        scope.launch { core.followNetworkRules(id) }
    }

    override fun removed(ids: List<Long>) {
        val gone = ids.toSet()
        synchronized(this) { publish(_items.value.filterNot { it.id in gone }) }
        _live.update { it - gone }
        _holds.update { it - gone }
    }

    override fun deleteFailed(paths: List<String>) {
        _deleteFailures.tryEmit(paths)
    }

    override fun allDone(action: String) {
        _whenDone.value = "NOTHING"
        _allDone.tryEmit(action)
    }

    override fun shareAsk(ids: List<Long>) {
        _shareAsks.value = ids.toSet()
    }

    /** `LIMITS`, `ALWAYS` or `NEVER` for every torrent waiting. */
    fun answerShare(answer: String, remember: Boolean) {
        _shareAsks.value = emptySet()
        scope.launch { core.answerShare(answer, remember) }
    }

    /** Asked again when another torrent finishes or the app starts anew. */
    fun postponeShare() {
        _shareAsks.value = emptySet()
    }

    override fun deletedChanged() {
        scope.launch { _deleted.value = core.deleted().map { it.toItem() } }
    }

    override fun requestsChanged() {
        if (::core.isInitialized) scope.launch { readRequests() }
    }

    @Synchronized
    private fun readRequests() {
        _requests.value = core.requests()
    }

    override fun devicesChanged() {
        if (::core.isInitialized) scope.launch { readDevices() }
    }

    @Synchronized
    private fun readDevices() {
        _devices.value = core.devices()
        _pairing.value = core.pairView()
        _findable.value = core.findable()
        _sent.value = core.sent()
        _offersOpen.value = core.offersOpen()
    }

    /** What this device is called on the others. */
    fun deviceName(): String = core.deviceName()

    suspend fun setDeviceName(name: String): String = withContext(Dispatchers.IO) {
        core.setDeviceName(name)
        core.deviceName()
    }

    suspend fun renameDevice(id: String, name: String) = withContext(Dispatchers.IO) { core.renameDevice(id, name) }

    fun forgetDevice(id: String) {
        scope.launch { core.forgetDevice(id) }
    }

    /** Lets other devices find this one for a few minutes. Turned on only by an action of the person. */
    fun setFindable(on: Boolean, version: String) {
        scope.launch(receiverCalls) { receiverOrder.withLock { runCatching { core.setFindable(on, version) } } }
    }

    /** Looks for devices on the local network; the reason when it couldn't. */
    suspend fun findDevices(onFound: (FfiFound) -> Unit): String? =
        core.findDevices(object : DeviceFinder {
            override fun found(device: FfiFound) = onFound(device)
        })

    /** The reason when it failed; meanwhile [pairing] has the number to compare. */
    suspend fun pairWith(address: String): String? = core.pairWith(address)

    /** The reason when a device didn't take new links; the other senders too. */
    suspend fun sendNew(device: String, items: List<DownloadItem>): String? =
        withContext(Dispatchers.IO) { core.sendNew(device, items.map { it.toFfi() }) }

    suspend fun sendTorrent(device: String, url: String, file: ByteArray?): String? =
        withContext(Dispatchers.IO) { core.sendTorrent(device, url, file) }

    suspend fun sendDownloads(device: String, ids: Collection<Long>): String? =
        withContext(Dispatchers.IO) { core.sendDownloads(device, ids.toList()) }

    /** Null when the files of these downloads were taken. */
    suspend fun sendFilesOf(device: String, ids: Collection<Long>): FfiRefusedFiles? =
        withContext(Dispatchers.IO) { core.sendFilesOf(device, ids.toList()) }

    /** Keeps the file behind [fd] open to be sent and takes the descriptor over; null when it isn't a plain file. */
    fun holdShared(fd: Int, name: String): FfiShareFile? = core.holdShared(fd, name)

    /** Closes files kept open, but for those a device still fetches. */
    fun releaseShared(files: List<FfiShareFile>) {
        scope.launch { core.releaseShared(files.map { it.place }) }
    }

    suspend fun sendFiles(device: String, files: List<FfiShareFile>): FfiRefusedFiles? =
        withContext(Dispatchers.IO) { core.sendFiles(device, files) }

    /** Offers the files of something sent once more; null when they were taken. */
    suspend fun sendAgain(id: Long): FfiRefusedFiles? = withContext(Dispatchers.IO) { core.sendAgain(id) }

    /** Takes offered files back; what is already there stays there. */
    fun stopSent(id: Long) {
        scope.launch { core.stopSent(id) }
    }

    /** Holds the files of an accepted offer back until they are resumed. */
    fun pauseSent(id: Long) {
        scope.launch { core.pauseSent(id) }
    }

    fun resumeSent(id: Long) {
        scope.launch { core.resumeSent(id) }
    }

    /** Takes sent files out of the list, ending what isn't over. The files themselves are never touched. */
    fun removeSent(ids: List<Long>) {
        scope.launch { core.removeSent(ids) }
    }

    /** The files of something sent, in the order they were chosen. */
    suspend fun sentFiles(id: Long): List<FfiSentFile> = withContext(Dispatchers.IO) { core.sentFiles(id) }

    /** Takes back the files being sent now, or all that wait when none are. */
    fun stopSending() {
        val open = sent.value.filter { it.offerOpen }.map { it.id }
        open.filter { it in sending.value }.ifEmpty { open }.forEach(::stopSent)
    }

    fun retrySent(id: Long) = core.retrySent(id)

    /** Takes back something not sent yet. */
    fun cancelSent(id: Long) = core.cancelSent(id)

    /** Asks the devices whose answers are missing. */
    fun refreshSent() {
        scope.launch { core.refreshSent() }
    }

    fun answerPairing(same: Boolean) = core.answerPairing(same)

    fun cancelPairing() = core.cancelPairing()

    /** What a request's card shows of its links. */
    suspend fun requestLinks(id: Long): FfiRequestLinks = withContext(Dispatchers.IO) { core.requestLinks(id) }

    /** How many bytes the files of an offer have together. */
    fun offerSize(id: Long): Long = core.requestLinks(id).sizes.sumOf { it.toLong() }

    /** The request's `add` message as JSON; null once it no longer waits. */
    suspend fun requestMessage(id: Long): String? = withContext(Dispatchers.IO) { core.requestMessage(id) }

    suspend fun acceptRequests(ids: List<Long>, how: FfiAcceptHow = FfiAcceptHow(false, false, null, null, null)): FfiAccepted =
        withContext(Dispatchers.IO) { core.acceptRequests(ids, how).also { readRequests() } }

    /** Rejects the ones still waiting; how many there were. */
    suspend fun rejectRequests(ids: List<Long>): Int =
        withContext(Dispatchers.IO) { core.rejectRequests(ids).toInt().also { readRequests() } }

    suspend fun restoreRequest(id: Long): Boolean =
        withContext(Dispatchers.IO) { core.restoreRequest(id).also { readRequests() } }

    /** Marks a request the add sheet took as accepted. */
    suspend fun finishRequest(id: Long): Boolean =
        withContext(Dispatchers.IO) { core.finishRequest(id).also { readRequests() } }

    override fun live(stats: List<FfiLive>) {
        _live.value = stats.associate { it.id to it.toLive() }
    }

    override fun sending(now: List<FfiSending>) {
        val before = _sending.value
        _sending.value = now.associateBy { it.id }
        // What keeps files that stopped from going on is read with the rest.
        if (before.filterValues { it.connected }.keys != now.filter { it.connected }.map { it.id }.toSet()) devicesChanged()
    }

    override fun torrentLive(changed: List<FfiTorrentLive>, removed: List<Long>) {
        _torrentLive.update { old -> old - removed.toSet() + changed.associateBy { it.id } }
    }

    override fun reload() {
        scope.launch {
            publish(core.downloads().map { it.toItem() })
            _deleted.value = core.deleted().map { it.toItem() }
            readRequests()
            readDevices()
            readHolds()
        }
    }

    /** A torrent's details and actions; the calls that wait for the network block. */
    val torrents: CoreInterface get() = core

    fun previewTorrent(bytes: ByteArray) = core.previewTorrent(bytes)
    fun fetchTorrent(url: String) = core.fetchTorrent(url)
    fun torrentLookup(magnet: String) = core.torrentLookup(magnet)
    fun addTorrent(add: dev.saganak.core.ffi.FfiAddTorrent) = core.addTorrent(add)

    /** The app came on screen or went away; live torrent figures pause while it is away. */
    fun setVisible(visible: Boolean) {
        if (::core.isInitialized) core.setVisible(visible)
    }

    override fun logChanged() = _logVersion.update { it + 1 }

    override fun statsChanged() = _statsVersion.update { it + 1 }

    override fun load(): Settings = SettingsJson.parse(core.settingsJson())

    override fun save(settings: Settings): Settings =
        SettingsJson.parse(core.updateSettingsJson(SettingsJson.write(core.settingsJson(), settings))).also { readHoldsSoon() }

    /** The service starts its queue by itself; kept for the screens that ask. */
    fun start() = Unit

    fun trimMemory() = Unit

    private fun CoreException.toError(): Exception = when (this) {
        is CoreException.Challenge -> DownloadError.Challenge(code, text)
        is CoreException.Http -> DownloadError.Http(code, text)
        is CoreException.Quota -> DownloadError.Quota(code, text)
        is CoreException.Failed -> DownloadError.Network(reason)
    }

    private fun <T> Result<T>.readable(): Result<T> = recoverCatching { throw if (it is CoreException) it.toError() else it }

    /** Reads a video page, or with [playlist] a playlist or channel, with yt-dlp. */
    suspend fun videoPage(url: String, playlist: Boolean): VideoPage =
        try {
            core.videoPage(url, playlist).toPage()
        } catch (e: CoreException) {
            throw e.toError()
        }

    /** Starts reading the playlist or channel at [url]; [cookies] are used only when it needs them. */
    fun openList(url: String, cookies: String?): FfiListPicker = core.openList(url, cookies)

    @Volatile
    private var containers: List<String> = emptyList()

    /** What the phone's ffmpeg can turn a download into. */
    suspend fun outputContainers(): List<String> =
        containers.ifEmpty { core.outputContainers().also { containers = it } }

    suspend fun ytdlpStatus(): HelperStatus = core.ytdlpStatus().toStatus()

    suspend fun checkYtdlp(): String? =
        try {
            core.checkYtdlp()
        } catch (e: CoreException) {
            throw e.toError()
        }

    private val _ytdlpInstall = MutableStateFlow<YtdlpInstall>(YtdlpInstall.Idle)
    val ytdlpInstall: StateFlow<YtdlpInstall> = _ytdlpInstall.asStateFlow()
    private val _ytdlpChanges = MutableStateFlow(0)
    /** Grows each time yt-dlp was installed or removed. */
    val ytdlpChanges: StateFlow<Int> = _ytdlpChanges.asStateFlow()
    private var ytdlpJob: Job? = null

    /** Installs or updates Sağanak's own yt-dlp; [ytdlpInstall] tells how it goes. */
    @Synchronized
    fun startYtdlpInstall() {
        if (ytdlpJob?.isActive == true) return
        _ytdlpInstall.value = YtdlpInstall.Running(0, 0)
        val progress = object : InstallProgress {
            override fun progress(done: ULong, total: ULong) = _ytdlpInstall.update {
                if (it is YtdlpInstall.Running) YtdlpInstall.Running(done.toLong(), total.toLong()) else it
            }
        }
        ytdlpJob = scope.launch {
            _ytdlpInstall.value = try {
                core.installYtdlp(progress)
                _ytdlpChanges.update { it + 1 }
                YtdlpInstall.Idle
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                val shown = if (e is CoreException) e.toError() else e
                YtdlpInstall.Failed(shown.message ?: e.javaClass.simpleName)
            }
        }
    }

    @Synchronized
    fun cancelYtdlpInstall() {
        ytdlpJob?.cancel()
        _ytdlpInstall.value = YtdlpInstall.Idle
    }

    /** Fails with a reason while yt-dlp is being installed or updated. */
    suspend fun uninstallYtdlp() = withContext(Dispatchers.IO) {
        try {
            core.uninstallYtdlp()
        } catch (e: CoreException) {
            throw e.toError()
        }
        _ytdlpChanges.update { it + 1 }
    }

    suspend fun probe(url: String, item: DownloadItem): ProbeResult =
        try {
            core.probe(url, item.options.toFfi()).toProbe(url)
        } catch (e: CoreException) {
            throw e.toError()
        }

    suspend fun collectLinks(url: String): List<PageLink> =
        try {
            core.collectLinks(url).map {
                PageLink(it.url, it.name, FileCategory.entries.firstOrNull { c -> c.name == it.category } ?: FileCategory.OTHER, it.text)
            }
        } catch (e: CoreException) {
            throw e.toError()
        }

    suspend fun listZip(url: String, options: RequestOptions): List<ZipItem> =
        try {
            core.listZip(url, options.toFfi()).map { ZipItem(it.name, it.size.toLong(), it.supported) }
        } catch (e: CoreException) {
            throw e.toError()
        }

    suspend fun probeStream(url: String, options: RequestOptions, choice: StreamChoice = StreamChoice()): StreamInfo? =
        try {
            core.probeStream(url, options.toFfi(), choice.toFfi())?.toInfo()
        } catch (e: CoreException) {
            throw e.toError()
        }

    suspend fun enqueue(items: List<DownloadItem>): List<DownloadItem> = withContext(Dispatchers.IO) {
        core.enqueue(items.map { it.toFfi() }).map { it.toItem() }
    }

    suspend fun diagnose(url: String, id: Long?): FfiDiagnosis = core.diagnose(url, id)

    suspend fun testConnection(): Result<Long> = runCatching { core.testConnection().toLong() }

    /** These reach the core in the order they were asked for. */
    private val receiverCalls = Dispatchers.IO.limitedParallelism(1)
    private val receiverOrder = Mutex()

    /** Listens for links from the local network if the settings say so, and stops if they don't. */
    fun startReceiver(name: String, version: String) {
        scope.launch(receiverCalls) { receiverOrder.withLock { runCatching { core.startReceiver(name, version) } } }
    }

    /** The port being listened on; null when links aren't received. */
    fun receiverPort(): Int? = core.receiverPort()?.toInt()

    fun receiverCode(): String = core.receiverCode()

    suspend fun renewReceiverCode(): String = core.renewReceiverCode()

    fun adoptReceiverCode(code: String, seenAt: Long): String = core.adoptReceiverCode(code, seenAt)

    /** When the extension in Firefox for Android last reached the app; 0 when never. */
    fun extensionSeenAt(): Long = core.extensionSeenAt()

    fun pause(ids: Collection<Long>) = core.pause(ids.toList())
    fun pauseAll(skipNonResumable: Boolean = false) = core.pauseAll(skipNonResumable)
    fun resume(ids: Collection<Long>) = core.resume(ids.toList())
    fun resumeAll() = core.resumeAll()

    fun expiredMatch(url: String): DownloadItem? = core.expiredMatch(url)?.toItem()

    fun parseMirrors(url: String, text: String): List<String> = core.parseMirrors(url, text)

    fun setMirrors(id: Long, mirrors: List<String>) {
        scope.launch { core.setMirrors(id, mirrors) }
    }

    fun restart(ids: Collection<Long>) {
        val list = ids.toList()
        scope.launch { core.restart(list) }
    }

    fun delete(ids: Collection<Long>, mode: DeleteMode) {
        val list = ids.toList()
        scope.launch { core.delete(list, mode.name) }
    }

    fun restore(ids: Collection<Long>) {
        val list = ids.toList()
        scope.launch { core.restore(list) }
    }

    fun downloadAgain(ids: Collection<Long>) {
        val list = ids.toList()
        scope.launch { core.downloadAgain(list) }
    }

    fun purge(ids: Collection<Long>) {
        val list = ids.toList()
        scope.launch { core.purge(list) }
    }

    fun emptyDeleted() {
        scope.launch { core.emptyDeleted() }
    }

    fun setSpeedLimit(id: Long, bytesPerSecond: Long) = core.setSpeedLimit(id, bytesPerSecond)
    fun setConnections(id: Long, connections: Int) = core.setConnections(id, connections)

    suspend fun applyVerification(id: Long, cookies: String, userAgent: String) = core.applyVerification(id, cookies, userAgent)

    suspend fun refreshLink(id: Long, newUrl: String, force: Boolean = false): RefreshResult {
        val answer = core.refreshLink(id, newUrl, force)
        return when {
            answer == "OK" -> RefreshResult.Ok
            answer == "FILE_CHANGED" -> RefreshResult.FileChanged
            answer.startsWith("SIZE_MISMATCH:") -> answer.split(':').let {
                RefreshResult.SizeMismatch(it.getOrNull(1)?.toLongOrNull() ?: -1, it.getOrNull(2)?.toLongOrNull() ?: -1)
            }
            else -> RefreshResult.Error(answer.removePrefix("ERROR:"))
        }
    }

    suspend fun verifyChecksum(id: Long, type: ChecksumType, expected: String?): String? = core.verifyChecksum(id, type.name, expected)

    suspend fun streamSegments(id: Long): List<StreamTrackView>? = core.streamSegments(id)?.map { it.toView() }

    fun retryStreamSegments(id: Long, track: Int, indices: Set<Int>) = core.retryStreamSegments(id, track, indices.toList())
    fun mergeStream(id: Long) = core.mergeStream(id)
    fun onScheduleFired(id: Long) = core.onScheduleFired(id)
    fun rescheduleAlarms() = core.reschedule()
    fun onSystemTimeout() = core.onSystemTimeout()
    fun onForegroundDenied() = core.onForegroundDenied()

    private val _network = MutableStateFlow(NetworkMonitor.State(connected = false, unmetered = true))
    /** The connection now, as the core was last told. */
    val network: StateFlow<NetworkMonitor.State> = _network.asStateFlow()

    fun setNetwork(connected: Boolean, unmetered: Boolean, type: NetType?) {
        _network.value = NetworkMonitor.State(connected, unmetered, type)
        core.setNetwork(connected, unmetered, type?.name)
    }

    fun log(level: String, category: String, message: String, downloadId: Long = 0, detail: String? = null) =
        core.log(level, category, downloadId, message, detail)

    fun logs(downloadId: Long, minLevel: String, search: String, limit: Int) =
        core.logs(FfiLogFilter(downloadId, minLevel, search, limit))

    fun exportLogs(downloadId: Long, minLevel: String, search: String, header: List<String>, dir: String): String =
        core.exportLogs(FfiLogFilter(downloadId, minLevel, search, 100_000), header, dir)

    suspend fun renameQueue(from: String, to: String) = withContext(Dispatchers.IO) { core.renameQueue(from, to) }

    suspend fun deleteQueue(name: String) = withContext(Dispatchers.IO) { core.deleteQueue(name) }

    fun clearLogs(downloadId: Long) {
        scope.launch { core.clearLogs(downloadId) }
    }

    fun stats(period: String, from: String?, to: String?): FfiStatsReport = core.stats(period, from, to)
    fun deleteStatsFile(id: Long) = core.deleteStatsFile(id)
    fun clearStats() = core.clearStats()

    companion object {
        /** Speed samples kept for a download's chart; the core keeps as many. */
        const val HISTORY = 120

        private const val LOOK_EVERY = 6 * 60 * 60 * 1000L
        /** After a look that failed, or one the user made. */
        private const val LOOK_AGAIN = 15 * 60 * 1000L

        fun start(config: CoreConfig, host: Host): DownloadController {
            val controller = DownloadController()
            controller.core = Core.start(config, host, controller)
            synchronized(controller) {
                val known = controller._items.value.associateBy { it.id }
                controller.publish(controller.core.downloads().map { known[it.id] ?: it.toItem() })
            }
            controller._deleted.value = controller.core.deleted().map { it.toItem() }
            controller._shareAsks.value = controller.core.shareAsks().toSet()
            controller.readRequests()
            controller.readDevices()
            controller.readHolds()
            return controller
        }
    }
}
