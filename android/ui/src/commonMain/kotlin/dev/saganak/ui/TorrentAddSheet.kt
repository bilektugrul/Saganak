package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.engine.Format
import dev.saganak.core.ffi.FfiAddTorrent
import dev.saganak.core.ffi.FfiLookup
import dev.saganak.core.ffi.FfiLookupHandle
import dev.saganak.core.ffi.FfiTorrentAddException
import dev.saganak.core.ffi.FfiTorrentPreview
import dev.saganak.data.ContentLayout
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.stringResource
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings

/** What a text is when it is a torrent: a magnet or bare info hash, or a link to a .torrent file. */
object TorrentText {
    private val hex = Regex("^[0-9a-fA-F]{40}$")
    private val base32 = Regex("^[A-Za-z2-7]{32}$")

    fun magnet(text: String): String? {
        val t = text.trim()
        return when {
            t.startsWith("magnet:?", ignoreCase = true) -> t
            hex.matches(t) || base32.matches(t) -> "magnet:?xt=urn:btih:$t"
            else -> null
        }
    }

    fun fileLink(text: String): String? {
        val t = text.trim()
        val path = t.substringBefore('?').substringBefore('#').lowercase()
        return t.takeIf { (it.startsWith("http://") || it.startsWith("https://")) && path.endsWith(".torrent") }
    }

    fun isTorrent(request: AddRequest) = request.torrentBytes != null || magnet(request.text) != null || fileLink(request.text) != null
}

private fun addErrorText(e: FfiTorrentAddException): String = when (e) {
    is FfiTorrentAddException.Failed -> e.detail
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TorrentAddSheet(vm: MainViewModel, request: AddRequest, onDismiss: () -> Unit) {
    val settings = LocalSettings.current
    val scope = rememberCoroutineScope()
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var preview by remember { mutableStateOf<FfiTorrentPreview?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var lookup by remember { mutableStateOf<FfiLookupHandle?>(null) }
    var progress by remember { mutableStateOf<FfiLookup?>(null) }
    val selected = remember { mutableStateListOf<Boolean>() }
    var search by remember { mutableStateOf("") }
    var layout by remember { mutableStateOf(settings.torrentContentLayout) }
    var startNow by remember { mutableStateOf(settings.torrentStartNow) }
    var adding by remember { mutableStateOf(false) }
    val magnet = remember(request) { TorrentText.magnet(request.text) }

    LaunchedEffect(request) {
        try {
            val found = withContext(Dispatchers.IO) {
                val bytes = request.torrentBytes
                val link = TorrentText.fileLink(request.text)
                when {
                    bytes != null -> vm.controller.previewTorrent(bytes)
                    link != null -> vm.controller.fetchTorrent(link)
                    magnet != null -> {
                        val handle = vm.controller.torrentLookup(magnet)
                        lookup = handle
                        val ticker = scope.launch {
                            while (isActive) {
                                progress = handle.progress()
                                delay(500)
                            }
                        }
                        try { handle.wait() } finally { ticker.cancel() }
                    }
                    else -> null
                }
            }
            lookup = null
            if (found != null) {
                preview = found
                selected.clear()
                selected.addAll(found.meta.files.map { true })
                if (found.existingId != 0L) error = null
            }
        } catch (e: FfiTorrentAddException) {
            lookup = null
            error = addErrorText(e)
        }
    }

    fun close() {
        lookup?.cancel()
        onDismiss()
    }

    fun add(withoutWaiting: Boolean) {
        val p = preview
        adding = true
        scope.launch {
            try {
                val priorities = if (p == null) emptyList() else {
                    val list = MutableList((p.meta.indices.maxOrNull()?.toInt() ?: -1) + 1) { "NORMAL" }
                    p.meta.indices.forEachIndexed { i, index -> if (!selected[i]) list[index.toInt()] = "SKIP" }
                    list
                }
                withContext(Dispatchers.IO) {
                    vm.controller.addTorrent(
                        FfiAddTorrent(
                            file = if (withoutWaiting) null else p?.bytes,
                            magnet = if (withoutWaiting || p == null) magnet else null,
                            priorities = if (withoutWaiting) emptyList() else priorities,
                            renamed = emptyList(),
                            rootName = null,
                            layout = layout.name,
                            storageKind = "DEFAULT",
                            dirRef = null,
                            queue = settings.torrentQueue,
                            start = startNow,
                            useExisting = false,
                            createFolder = false,
                            scheduledAt = 0,
                            origin = when {
                                request.torrentBytes != null -> "FILE"
                                magnet != null -> "MAGNET"
                                else -> "URL"
                            },
                        )
                    )
                }
                lookup?.cancel()
                onDismiss()
            } catch (e: FfiTorrentAddException) {
                error = addErrorText(e)
            } finally {
                adding = false
            }
        }
    }

    ModalBottomSheet(onDismissRequest = ::close, sheetState = sheet) {
        Column(
            Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(stringResource(Res.string.torrent_add_title), style = MaterialTheme.typography.titleLarge)
            val p = preview
            if (p == null && error == null) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    CircularProgressIndicator(Modifier.size(24.dp))
                    Column {
                        Text(stringResource(if (magnet != null) Res.string.torrent_looking_up else Res.string.torrent_reading))
                        progress?.let {
                            Text(
                                stringResource(
                                    Res.string.torrent_lookup_line,
                                    (it.elapsedMs / 1000u).toInt(), it.trackers.toInt(), it.dhtNodes.toInt(), it.peersSeen.toInt(),
                                ),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                if (magnet != null) {
                    Text(
                        stringResource(Res.string.torrent_lookup_privacy),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = ::close) { Text(stringResource(Res.string.torrent_stop)) }
                        TextButton(onClick = { add(withoutWaiting = true) }, enabled = !adding) {
                            Text(stringResource(Res.string.torrent_add_without_waiting))
                        }
                    }
                }
            }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (p != null) {
                Text(p.meta.name, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(
                    "${Format.bytes(p.meta.total.toLong())} · ${p.meta.files.size} · ${p.meta.hash.take(12)}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (p.longPaths) Text(stringResource(Res.string.torrent_long_paths), color = MaterialTheme.colorScheme.error)
                OutlinedTextField(
                    search, { search = it },
                    label = { Text(stringResource(Res.string.torrent_search_files)) },
                    singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
                val shown = p.meta.files.indices.filter { search.isBlank() || p.meta.files[it].path.contains(search, ignoreCase = true) }
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    TextButton(onClick = { shown.forEach { selected[it] = true } }) { Text(stringResource(Res.string.torrent_all)) }
                    TextButton(onClick = { shown.forEach { selected[it] = false } }) { Text(stringResource(Res.string.torrent_none)) }
                    TextButton(onClick = { shown.forEach { selected[it] = !selected[it] } }) { Text(stringResource(Res.string.torrent_invert)) }
                }
                LazyColumn(Modifier.fillMaxWidth().height(280.dp)) {
                    items(shown, key = { it }) { i ->
                        val f = p.meta.files[i]
                        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                            Checkbox(selected.getOrElse(i) { true }, { selected[i] = it })
                            Text(f.path, Modifier.weight(1f), maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
                            Text(Format.bytes(f.size.toLong()), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                val chosen = p.meta.files.indices.filter { selected.getOrElse(it) { true } }
                Text(
                    stringResource(Res.string.torrent_selection, chosen.size, p.meta.files.size, Format.bytes(chosen.sumOf { p.meta.files[it].size.toLong() })),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (chosen.isEmpty()) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for ((l, title) in listOf(
                        ContentLayout.ORIGINAL to Res.string.torrent_layout_original,
                        ContentLayout.SUBFOLDER to Res.string.torrent_layout_subfolder,
                        ContentLayout.NO_SUBFOLDER to Res.string.torrent_layout_none,
                    )) {
                        FilterChip(selected = layout == l, onClick = { layout = l }, label = { Text(stringResource(title)) })
                    }
                }
                ToggleRow(stringResource(Res.string.settings_torrent_start_now), startNow) { startNow = it }
                Spacer(Modifier.height(4.dp))
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = ::close) { Text(stringResource(Res.string.action_cancel)) }
                    Button(onClick = { add(withoutWaiting = false) }, enabled = !adding && chosen.isNotEmpty()) {
                        Text(stringResource(Res.string.action_download))
                    }
                }
            }
        }
    }
}
