package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableStateMapOf
import dev.saganak.core.ffi.FfiRename
import dev.saganak.core.ffi.torrentNameAllowed
import dev.saganak.core.str
import dev.saganak.data.StorageKind
import dev.saganak.engine.UrlPatterns
import kotlinx.coroutines.Job
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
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
import org.jetbrains.compose.resources.pluralStringResource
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

    fun isTorrent(request: AddRequest) = request.torrentBytes != null || isTorrent(request.text)

    private fun isTorrent(text: String) = magnet(text) != null || fileLink(text) != null

    fun origin(request: AddRequest) = when {
        request.torrentBytes != null -> "FILE"
        magnet(request.text) != null -> "MAGNET"
        else -> "URL"
    }

    /** One request per torrent in the text and one for the other links; null without a torrent. */
    fun split(request: AddRequest): List<AddRequest>? {
        if (request.torrentBytes != null) return listOf(request)
        val (torrents, rest) = request.text.lines().map { it.trim() }.filter { it.isNotEmpty() }.partition(::isTorrent)
        if (torrents.isEmpty()) return null
        val links = UrlPatterns.extractUrls(rest.joinToString("\n"))
        val texts = torrents.distinct() + listOfNotNull(links.takeIf { it.isNotEmpty() }?.joinToString("\n"))
        return texts.mapIndexed { i, text -> request.copy(text = text, requestId = request.requestId.takeIf { i == 0 }) }
    }
}

/** Android's file picker folders open every file through another app, which adds up. */
private const val MANY_SAF_FILES = 2000

private fun renamedPath(path: String, name: String) = path.substringBeforeLast('/', "").let { if (it.isEmpty()) name else "$it/$name" }

private fun addErrorText(e: FfiTorrentAddException): String = when (e) {
    is FfiTorrentAddException.Failed -> {
        val subject = e.detail.substringAfter(": ")
        when (e.kind) {
            "DUPLICATE" -> str(Res.string.torrent_error_duplicate)
            "EXISTING_FILES" -> str(Res.string.torrent_error_existing, e.count.toInt())
            "FOLDER_MISSING" -> str(Res.string.torrent_error_folder_missing, subject)
            "NO_SPACE" -> str(Res.string.torrent_error_no_space, Format.bytes(e.count.toLong()), Format.bytes(e.free.toLong()))
            "DISABLED" -> str(Res.string.torrent_error_disabled)
            "TOO_LARGE" -> str(Res.string.torrent_error_too_large)
            "V2_ONLY" -> str(Res.string.torrent_error_v2_only)
            "UNSAFE_NAME" -> str(Res.string.torrent_error_unsafe_name, subject)
            "DESTINATION_CLAIMED" -> str(Res.string.torrent_error_claimed, e.detail.removePrefix("another torrent uses "))
            "NOT_WRITABLE" -> str(Res.string.torrent_error_not_writable, subject)
            else -> e.detail
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun TorrentAddSheet(vm: MainViewModel, request: AddRequest, onDismiss: () -> Unit) {
    val settings = LocalSettings.current
    val scope = rememberCoroutineScope()
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var preview by remember { mutableStateOf<FfiTorrentPreview?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var filesExist by remember { mutableStateOf(false) }
    var lookup by remember { mutableStateOf<FfiLookupHandle?>(null) }
    var progress by remember { mutableStateOf<FfiLookup?>(null) }
    val selected = remember { mutableStateListOf<Boolean>() }
    var search by remember { mutableStateOf("") }
    var layout by remember { mutableStateOf(settings.torrentContentLayout) }
    var startNow by remember { mutableStateOf(settings.torrentStartNow) }
    var adding by remember { mutableStateOf(false) }
    val magnet = remember(request) { TorrentText.magnet(request.text) }
    val platform = LocalPlatformUi.current
    val withStorage = platform.rememberStorageAccess()
    val place by vm.torrentQueue.place.collectAsState()
    var kind by remember { mutableStateOf(settings.torrentDir?.let(::folderKind) ?: settings.storageKind) }
    var dirRef by remember { mutableStateOf(settings.torrentDir ?: settings.storageDir) }
    var chooseLocation by remember { mutableStateOf(false) }
    var apart by remember { mutableStateOf(settings.torrentIncompleteDir != null) }
    var folderName by remember { mutableStateOf("") }
    val renamed = remember { mutableStateMapOf<Int, String>() }
    var renaming by remember { mutableStateOf<Int?>(null) }

    LaunchedEffect(request) {
        try {
            val found = withContext(Dispatchers.IO) {
                var ticker: Job? = null
                try {
                    vm.controller.readTorrent(request) { handle ->
                        lookup = handle
                        ticker = scope.launch {
                            while (isActive) {
                                progress = handle.progress()
                                delay(500)
                            }
                        }
                    }
                } finally {
                    ticker?.cancel()
                }
            }
            lookup = null
            if (found != null) {
                preview = found
                selected.clear()
                selected.addAll(found.excluded.map { !it })
                renamed.clear()
                folderName = found.meta.run { if (files.size == 1) name.substringBeforeLast('.') else name }
                if (found.existingId != 0L) error = null
            }
        } catch (e: FfiTorrentAddException) {
            lookup = null
            error = addErrorText(e)
        }
    }

    val sendTo = rememberDeviceSender(vm.controller) {
        lookup?.cancel()
        onDismiss()
    }

    fun send() {
        val url = magnet ?: TorrentText.fileLink(request.text) ?: preview?.magnet ?: return
        val file = preview?.bytes
        sendTo { device -> vm.controller.sendTorrent(device, url, file) }
    }

    fun close() {
        lookup?.cancel()
        onDismiss()
    }

    fun add(withoutWaiting: Boolean, withWaiting: Boolean = false, useExisting: Boolean = false) {
        val p = preview
        adding = true
        error = null
        filesExist = false
        scope.launch {
            try {
                val priorities = if (p == null) emptyList() else {
                    val list = MutableList((p.meta.indices.maxOrNull()?.toInt() ?: -1) + 1) { "NORMAL" }
                    p.meta.indices.forEachIndexed { i, index -> if (!selected[i]) list[index.toInt()] = "SKIP" }
                    list
                }
                val add = FfiAddTorrent(
                    file = if (withoutWaiting) null else p?.bytes,
                    magnet = if (withoutWaiting || p == null) magnet else null,
                    priorities = if (withoutWaiting) emptyList() else priorities,
                    renamed = if (p == null) emptyList() else renamed.map { (i, path) -> FfiRename(p.meta.indices[i], path) },
                    rootName = folderName.trim().ifEmpty { null },
                    layout = layout.name,
                    storageKind = kind.name,
                    dirRef = platform.resolveDirRef(kind, dirRef, settings.hideDefaultFolder),
                    incompleteDir = settings.torrentIncompleteDir.takeIf { apart },
                    queue = settings.torrentQueue,
                    start = startNow,
                    useExisting = useExisting,
                    createFolder = kind != StorageKind.SAF,
                    scheduledAt = 0,
                    origin = TorrentText.origin(request),
                )
                withContext(Dispatchers.IO) { vm.controller.addTorrent(add) }
                vm.finishRequest(request.requestId)
                if (withWaiting) vm.torrentQueue.addWaiting(add)
                lookup?.cancel()
                onDismiss()
            } catch (e: FfiTorrentAddException) {
                error = addErrorText(e)
                filesExist = e is FfiTorrentAddException.Failed && e.kind == "EXISTING_FILES"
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
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(Res.string.torrent_add_title), Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
                if (place.total > 1) Text("${place.index} / ${place.total}", color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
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
                        TextButton(onClick = { withStorage(kind) { add(withoutWaiting = true) } }, enabled = !adding) {
                            Text(stringResource(Res.string.torrent_add_without_waiting))
                        }
                    }
                    SendButton(vm.controller, enabled = !adding, onClick = ::send)
                }
            }
            error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            if (filesExist) TextButton(
                onClick = { withStorage(kind) { add(withoutWaiting = false, useExisting = true) } },
                enabled = !adding,
            ) { Text(stringResource(Res.string.torrent_error_use_existing)) }
            if (p != null) {
                Text(p.meta.name, style = MaterialTheme.typography.titleMedium, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(
                    "${Format.bytes(p.meta.total.toLong())} · ${pluralStringResource(Res.plurals.stats_files, p.meta.files.size, p.meta.files.size)} · ${p.meta.hash.take(12)}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (p.longPaths) Text(stringResource(Res.string.torrent_long_paths), color = MaterialTheme.colorScheme.error)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Outlined.Folder, null, Modifier.size(20.dp))
                    Text(
                        platform.describeLocation(kind, platform.resolveDirRef(kind, dirRef, settings.hideDefaultFolder)),
                        style = MaterialTheme.typography.bodyMedium, maxLines = 2, overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f).padding(horizontal = 10.dp),
                    )
                    TextButton(onClick = { chooseLocation = true }) { Text(stringResource(Res.string.action_change)) }
                }
                settings.torrentIncompleteDir?.let { dir ->
                    ToggleRow(stringResource(Res.string.torrent_apart), apart, platform.describeLocation(folderKind(dir), dir)) { apart = it }
                }
                if (kind == StorageKind.SAF && p.meta.files.size > MANY_SAF_FILES) Text(
                    stringResource(Res.string.torrent_many_saf_files, p.meta.files.size),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
                if (p.meta.files.size > 10) FileSearchField(search) { search = it }
                val names = renamed.toMap()
                val paths = remember(p, names) { p.meta.files.mapIndexed { i, f -> names[i] ?: f.path } }
                val shown = rememberMatching(paths, remember(p) { p.meta.files.map { it.size } }, search)
                if (p.meta.files.size > 1) Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    TextButton(onClick = { shown.forEach { selected[it] = true } }) { Text(stringResource(Res.string.torrent_all)) }
                    TextButton(onClick = { shown.forEach { selected[it] = false } }) { Text(stringResource(Res.string.torrent_none)) }
                    TextButton(onClick = { shown.forEach { selected[it] = !selected[it] } }) { Text(stringResource(Res.string.torrent_invert)) }
                }
                LazyColumn(Modifier.fillMaxWidth().heightIn(max = 280.dp)) {
                    items(shown, key = { it }) { i ->
                        val f = p.meta.files[i]
                        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                            Checkbox(selected.getOrElse(i) { true }, { selected[i] = it })
                            Text(renamed[i] ?: f.path, Modifier.weight(1f).clickable { renaming = i }, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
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
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for ((l, title) in listOf(
                        ContentLayout.ORIGINAL to Res.string.torrent_layout_original,
                        ContentLayout.SUBFOLDER to Res.string.torrent_layout_subfolder,
                        ContentLayout.NO_SUBFOLDER to Res.string.torrent_layout_none,
                    )) {
                        FilterChip(selected = layout == l, onClick = { layout = l }, label = { Text(stringResource(title)) })
                    }
                }
                val hasFolder = layout == ContentLayout.SUBFOLDER || (layout == ContentLayout.ORIGINAL && p.meta.files.size > 1)
                val badFolder = hasFolder && folderName.isNotBlank() && !torrentNameAllowed(folderName.trim())
                if (hasFolder) OutlinedTextField(
                    folderName, { folderName = it },
                    label = { Text(stringResource(Res.string.torrent_folder_name)) },
                    isError = badFolder,
                    supportingText = if (badFolder) ({ Text(stringResource(Res.string.torrent_bad_name)) }) else null,
                    singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
                ToggleRow(stringResource(Res.string.settings_torrent_start_now), startNow) { startNow = it }
                Spacer(Modifier.height(4.dp))
                SendButton(vm.controller, enabled = !adding, Modifier.align(Alignment.End), ::send)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = ::close) { Text(stringResource(Res.string.action_cancel)) }
                    Button(
                        onClick = { withStorage(kind) { add(withoutWaiting = false) } },
                        enabled = !adding && chosen.isNotEmpty() && !badFolder,
                    ) {
                        Text(stringResource(Res.string.action_download))
                    }
                }
                if (place.torrents > 0) TextButton(
                    onClick = { withStorage(kind) { add(withoutWaiting = false, withWaiting = true) } },
                    enabled = !adding && chosen.isNotEmpty() && !badFolder,
                    modifier = Modifier.align(Alignment.End),
                ) { Text(stringResource(Res.string.torrent_add_all)) }
            }
        }
    }

    if (chooseLocation) {
        platform.LocationChooser(
            hideDefault = settings.hideDefaultFolder,
            onChosen = { k, ref -> kind = k; dirRef = ref; chooseLocation = false },
            onDismiss = { chooseLocation = false },
        )
    }
    val files = preview?.meta?.files
    renaming?.let { i ->
        val path = renamed[i] ?: files?.getOrNull(i)?.path ?: return@let
        RenameFileDialog(
            path = path,
            taken = { new -> files.orEmpty().indices.any { it != i && (renamed[it] ?: files!![it].path).equals(new, ignoreCase = true) } },
            onRename = { renamed[i] = it; renaming = null },
            onDismiss = { renaming = null },
        )
    }
}

@Composable
internal fun RenameFileDialog(path: String, taken: (String) -> Boolean, onRename: (String) -> Unit, onDismiss: () -> Unit) {
    var name by remember { mutableStateOf(path.substringAfterLast('/')) }
    val new = renamedPath(path, name.trim())
    val ok = torrentNameAllowed(name.trim()) && !taken(new)
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.torrent_rename_file)) },
        text = {
            OutlinedTextField(
                name, { name = it },
                label = { Text(stringResource(Res.string.add_file_name)) },
                isError = !ok,
                supportingText = if (ok) null else ({ Text(stringResource(Res.string.torrent_bad_name)) }),
                singleLine = true, modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = { TextButton(onClick = { onRename(new) }, enabled = ok) { Text(stringResource(Res.string.action_ok)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}
