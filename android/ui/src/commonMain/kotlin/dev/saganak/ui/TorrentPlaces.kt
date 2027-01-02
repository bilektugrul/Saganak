package dev.saganak.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.lifecycle.viewModelScope
import dev.saganak.core.ffi.FfiTorrentCallException
import dev.saganak.core.str
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private fun callErrorText(e: FfiTorrentCallException): String = when (e) {
    is FfiTorrentCallException.Failed -> when (e.kind) {
        "BUSY" -> str(Res.string.torrent_error_busy)
        "BAD_NAME" -> str(Res.string.torrent_bad_name)
        "NO_FOLDER" -> str(Res.string.torrent_error_no_folder)
        "NO_METADATA" -> str(Res.string.torrent_no_file_list)
        "TAKEN" -> str(Res.string.torrent_error_taken)
        "NO_SPACE" -> str(Res.string.torrent_error_move_space)
        "BORROWED" -> str(Res.string.torrent_error_borrowed)
        else -> e.detail
    }
}

/** Runs [call] in the background and says why it was refused. */
@Composable
private fun rememberCall(vm: MainViewModel, done: () -> Unit): (() -> Unit) -> Unit {
    val platform = LocalPlatformUi.current
    return { call ->
        vm.viewModelScope.launch {
            try {
                withContext(Dispatchers.IO) { call() }
            } catch (e: FfiTorrentCallException) {
                platform.toast(callErrorText(e))
            }
            done()
        }
    }
}

/** Asks for a new name for the file or folder at the path it is called with. */
@Composable
internal fun rememberRenaming(vm: MainViewModel, id: Long, done: () -> Unit): (String) -> Unit {
    var path by rememberSaveable { mutableStateOf<String?>(null) }
    val call = rememberCall(vm, done)
    path?.takeIf { LocalPageOnTop.current }?.let { old ->
        RenameFileDialog(
            old, taken = { false },
            onRename = { new ->
                path = null
                if (new != old) call { vm.controller.torrents.renameInTorrent(id, old, new.substringAfterLast('/')) }
            },
            onDismiss = { path = null },
        )
    }
    return remember { { path = it } }
}

@Composable
internal fun RenameTorrent(vm: MainViewModel, id: Long, name: String, onDone: () -> Unit) {
    val call = rememberCall(vm, onDone)
    RenameFileDialog(name, taken = { false }, onRename = { new -> call { vm.controller.torrents.renameInTorrent(id, null, new) } }, onDismiss = onDone)
}

@Composable
internal fun MoveTorrent(vm: MainViewModel, id: Long, onDone: () -> Unit) {
    val platform = LocalPlatformUi.current
    val hideDefault = LocalSettings.current.hideDefaultFolder
    val withStorage = platform.rememberStorageAccess()
    val call = rememberCall(vm) {}
    platform.LocationChooser(
        hideDefault = hideDefault,
        onChosen = { kind, ref ->
            withStorage(kind) { call { vm.controller.torrents.moveTorrent(id, kind.name, platform.resolveDirRef(kind, ref, hideDefault)) } }
            onDone()
        },
        onDismiss = onDone,
    )
}
