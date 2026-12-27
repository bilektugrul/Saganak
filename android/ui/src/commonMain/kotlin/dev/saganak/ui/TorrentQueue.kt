package dev.saganak.ui

import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiAddTorrent
import dev.saganak.core.ffi.FfiLookupHandle
import dev.saganak.core.ffi.FfiTorrentAddException
import dev.saganak.core.ffi.FfiTorrentPreview
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** Reads what the request offers; a magnet is looked up first, and [lookup] can follow or cancel that. Blocks. */
fun DownloadController.readTorrent(request: AddRequest, lookup: (FfiLookupHandle) -> Unit): FfiTorrentPreview? {
    val bytes = request.torrentBytes
    val link = TorrentText.fileLink(request.text)
    val magnet = TorrentText.magnet(request.text)
    return when {
        bytes != null -> previewTorrent(bytes)
        link != null -> fetchTorrent(link)
        magnet != null -> torrentLookup(magnet).also(lookup).wait()
        else -> null
    }
}

/** Several torrents offered at once: the add sheet shows them one by one, or takes the rest with the same settings. */
class TorrentQueue(
    private val controller: DownloadController,
    private val current: MutableStateFlow<AddRequest?>,
    private val scope: CoroutineScope,
) {
    /** [index] is the shown request's place, starting at 1; [waiting] come after it. */
    data class Place(val index: Int = 1, val waiting: List<AddRequest> = emptyList()) {
        val total get() = index + waiting.size
        val torrents get() = waiting.count(TorrentText::isTorrent)
    }

    private val _place = MutableStateFlow(Place())
    val place: StateFlow<Place> = _place.asStateFlow()

    /** Whether the incoming request [id] is shown or waits here. */
    fun holds(id: Long): Boolean = current.value?.requestId == id || _place.value.waiting.any { it.requestId == id }

    fun open(requests: List<AddRequest>) {
        if (requests.isEmpty()) return
        val shown = current.value
        if (shown == null) {
            _place.value = Place(waiting = requests.drop(1))
            current.value = requests.first()
        } else {
            _place.value = _place.value.let { it.copy(waiting = it.waiting + requests) }
        }
    }

    /** Puts these in the shown request's place. */
    fun replace(requests: List<AddRequest>) {
        _place.value = _place.value.let { it.copy(waiting = requests.drop(1) + it.waiting) }
        current.value = requests.first()
    }

    fun next() {
        val now = _place.value
        _place.value = if (now.waiting.isEmpty()) Place() else Place(now.index + 1, now.waiting.drop(1))
        current.value = now.waiting.firstOrNull()
    }

    /** Adds the waiting torrents like [like]. One that can't be added comes back in the sheet, which says why. */
    fun addWaiting(like: FfiAddTorrent) {
        val (torrents, others) = _place.value.waiting.partition(TorrentText::isTorrent)
        _place.value = _place.value.copy(waiting = others)
        for (request in torrents) scope.launch {
            try {
                withContext(Dispatchers.IO) {
                    val found = controller.readTorrent(request) {} ?: return@withContext
                    controller.addTorrent(
                        like.copy(
                            file = found.bytes, magnet = null, priorities = emptyList(), renamed = emptyList(), rootName = null,
                            useExisting = false, origin = TorrentText.origin(request),
                        )
                    )
                    request.requestId?.let { controller.finishRequest(it) }
                }
            } catch (e: FfiTorrentAddException) {
                open(listOf(request))
            }
        }
    }
}
