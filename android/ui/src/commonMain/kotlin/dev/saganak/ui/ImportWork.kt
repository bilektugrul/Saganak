package dev.saganak.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiImportPlan
import dev.saganak.core.ffi.FfiImportProgress
import dev.saganak.core.ffi.FfiImportResult
import dev.saganak.core.ffi.FfiLastImport
import dev.saganak.core.ffi.HostException
import dev.saganak.core.ffi.ImportDraft
import dev.saganak.core.str
import dev.saganak.data.Prefs
import dev.saganak.data.StorageKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

enum class ImportStep { PICK, TORRENTS, LIST, DONE }

const val MAX_LIST_BYTES = 64 * 1024 * 1024

/** An import on its way, kept by the view model so that turning the phone doesn't end it. */
class ImportWork(private val controller: DownloadController, private val prefs: Prefs, val scope: CoroutineScope) {
    var step by mutableStateOf(ImportStep.PICK)
        private set
    /** Whether the torrent files come from Flud rather than from nowhere in particular. */
    var flud by mutableStateOf(false)
        private set
    /** The app the list is from; empty for plain files. */
    var app by mutableStateOf("")
        private set
    var torrents by mutableStateOf<PickedTorrents?>(null)
        private set
    /** Where the torrents' files are. */
    var folder by mutableStateOf<Pair<StorageKind, String?>?>(null)
        private set
    var plan by mutableStateOf<FfiImportPlan?>(null)
        private set
    var result by mutableStateOf<FfiImportResult?>(null)
        private set
    var progress by mutableStateOf<FfiImportProgress?>(null)
        private set
    /** Something is being read; nothing can be changed meanwhile. */
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var last by mutableStateOf<FfiLastImport?>(null)
        private set
    private var draft: ImportDraft? = null

    fun refreshLast() {
        scope.launch { last = controller.lastImport() }
    }

    fun askTorrents(fromFlud: Boolean) {
        flud = fromFlud
        torrents = null
        folder = null
        error = null
        step = ImportStep.TORRENTS
    }

    fun reading() {
        busy = true
        error = null
    }

    fun picked(files: PickedTorrents) {
        busy = false
        torrents = files
        draft = null
    }

    fun showFolder(kind: StorageKind, dir: String?) {
        folder = kind to dir
        if (step == ImportStep.LIST) planAgain()
    }

    fun forgetFolder() {
        folder = null
    }

    fun openList(name: String, bytes: ByteArray?) = work {
        if (bytes == null) {
            error = str(Res.string.import_too_large)
            return@work
        }
        controller.importFile(name, bytes)
            .onSuccess {
                flud = false
                torrents = null
                folder = null
                show(it)
            }
            .onFailure { error = (it as? HostException.Failed)?.reason ?: str(Res.string.import_too_large) }
    }

    fun showList() {
        val files = torrents?.takeIf { it.count > 0 } ?: return
        work { show(draft ?: controller.importTorrents(if (flud) "FLUD" else "FILES", files.files)) }
    }

    fun planAgain() {
        val made = draft ?: return
        work { show(made) }
    }

    private suspend fun show(made: ImportDraft) {
        draft = made
        app = made.app()
        val place = folder
        plan = withContext(Dispatchers.IO) {
            made.setFolder(place?.first?.name.orEmpty(), place?.second.orEmpty())
            made.plan()
        }
        step = ImportStep.LIST
    }

    fun tick(key: String, on: Boolean) {
        draft?.setTicked(key, on) ?: return
        plan = plan?.let { p -> p.copy(items = p.items.map { if (it.key == key) it.copy(ticked = on) else it }) }
    }

    fun tickAll(on: Boolean) {
        val made = draft ?: return
        val before = plan ?: return
        work {
            withContext(Dispatchers.IO) { before.items.forEach { if (it.able && it.ticked != on) made.setTicked(it.key, on) } }
            plan = before.copy(items = before.items.map { if (it.able) it.copy(ticked = on) else it })
        }
    }

    fun tickSetting(key: String, on: Boolean) {
        draft?.setSetting(key, on) ?: return
        plan = plan?.let { p -> p.copy(settings = p.settings.map { if (it.key == key) it.copy(on = on) else it }) }
    }

    fun tickCookies(on: Boolean) {
        draft?.setCookies(on) ?: return
        plan = plan?.copy(withCookies = on)
    }

    fun leaveOutMissing(key: String, on: Boolean) {
        draft?.leaveOutMissing(key, on) ?: return
        planAgain()
    }

    fun apply() {
        val made = draft ?: return
        if (busy || progress != null) return
        error = null
        progress = made.progress()
        scope.launch {
            val watch = launch {
                while (true) {
                    delay(200)
                    progress = made.progress()
                }
            }
            try {
                val done = withContext(Dispatchers.IO) {
                    made.apply().also { if (it != null) prefs.reload() }
                }
                if (done == null) {
                    error = str(Res.string.import_busy)
                } else {
                    result = done
                    step = ImportStep.DONE
                }
            } finally {
                watch.cancel()
                progress = null
            }
        }
    }

    fun stop() {
        draft?.stop()
    }

    /** [onDone] gets how many were removed, or null when nothing could be undone. */
    fun undo(onDone: (Int?) -> Unit) = work {
        val undone = controller.undoImport()
        withContext(Dispatchers.IO) { prefs.reload() }
        last = controller.lastImport()
        if (undone != null) reset()
        onDone(undone?.removed?.toInt())
    }

    /** One step back; false where the page closes instead: at both ends, and while something goes on without it. */
    fun back(): Boolean {
        if (busy || progress != null) return false
        error = null
        when (step) {
            ImportStep.PICK -> return false
            ImportStep.DONE -> {
                reset()
                return false
            }
            ImportStep.TORRENTS -> reset()
            ImportStep.LIST -> if (torrents != null) step = ImportStep.TORRENTS else reset()
        }
        return true
    }

    fun reset() {
        step = ImportStep.PICK
        torrents = null
        folder = null
        plan = null
        result = null
        error = null
        draft = null
    }

    private fun work(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try {
                block()
            } finally {
                busy = false
            }
        }
    }
}
