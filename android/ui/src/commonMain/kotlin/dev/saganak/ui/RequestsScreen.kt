package dev.saganak.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiAcceptHow
import dev.saganak.core.ffi.FfiRequest
import dev.saganak.core.ffi.FfiRequestLinks
import dev.saganak.core.ffi.FfiSent
import dev.saganak.data.StorageKind
import dev.saganak.engine.FileCategory
import dev.saganak.engine.FileNames
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import dev.saganak.ui.theme.LocalSettings
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.getPluralString
import org.jetbrains.compose.resources.getString
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

val FfiRequest.waiting: Boolean get() = state == "WAITING"

/** How long a rejected request can be brought back; the core forgets what it carried after that. */
private const val UNDO_MS = 10 * 60_000L

private const val FOLDED_LINKS = 3

private val Plain = FfiAcceptHow(paused = false, mainQueue = false, queue = null, kind = null, dirRef = null)

/** What waits for an answer and what was answered lately; [focus] is scrolled to and outlined. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun RequestsScreen(vm: MainViewModel, focus: Long?, onBack: () -> Unit) {
    val scope = rememberCoroutineScope()
    val settings = LocalSettings.current
    val platform = LocalPlatformUi.current
    val withStorage = platform.rememberStorageAccess()
    val requests by vm.requests.collectAsStateWithLifecycle()
    val waiting = requests.filter { it.waiting }
    val answered = requests.filterNot { it.waiting }
    val snackbar = remember { SnackbarHostState() }
    val list = rememberLazyListState()
    val notifications = platform.notificationPermission(rememberResumeTick())?.takeIf { !it.granted }
    var menu by remember { mutableStateOf(false) }
    var confirmRejectAll by remember { mutableStateOf(false) }
    var noRoom by remember { mutableStateOf(emptyMap<Long, Long>()) }
    var folderFor by remember { mutableStateOf<Long?>(null) }

    val sent by vm.controller.sent.collectAsStateWithLifecycle()
    LaunchedEffect(Unit) { vm.controller.refreshSent() }

    var shown by rememberSaveable(focus) { mutableStateOf(false) }
    LaunchedEffect(focus, waiting.isEmpty()) {
        val index = waiting.indexOfFirst { it.id == focus }
        if (!shown && index >= 0) {
            shown = true
            list.scrollToItem(if (notifications == null) index else index + 1)
        }
    }

    fun accept(ids: List<Long>, how: FfiAcceptHow = Plain) {
        val kind = how.kind?.let(StorageKind::valueOf) ?: settings.storageKind
        withStorage(kind) {
            scope.launch {
                val done = vm.controller.acceptRequests(ids, how)
                noRoom = noRoom - ids.toSet() + done.noRoom.associate { it.id to it.missing.toLong() }
                val one = done.choose.singleOrNull().takeIf { ids.size == 1 }
                when {
                    one != null -> vm.openRequest(one)
                    done.choose.isNotEmpty() ->
                        snackbar.showSnackbar(getString(Res.string.requests_accepted_choose, done.accepted.toInt(), done.choose.size))
                    done.accepted > 0u -> {
                        val n = done.accepted.toInt()
                        snackbar.showSnackbar(getPluralString(Res.plurals.requests_accepted, n, n))
                    }
                }
            }
        }
    }

    fun reject(ids: List<Long>) {
        scope.launch {
            val n = vm.controller.rejectRequests(ids)
            if (n == 0) return@launch
            val answer = snackbar.showSnackbar(
                getPluralString(Res.plurals.requests_rejected, n, n),
                actionLabel = getString(Res.string.request_undo),
                duration = SnackbarDuration.Long,
            )
            if (answer == SnackbarResult.ActionPerformed) ids.forEach { vm.controller.restoreRequest(it) }
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.requests_title), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                actions = {
                    if (waiting.isNotEmpty()) Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                        DropdownMenu(menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(Res.string.requests_accept_all)) },
                                onClick = { menu = false; accept(waiting.map { it.id }) },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(Res.string.requests_reject_all)) },
                                onClick = { menu = false; confirmRejectAll = true },
                            )
                        }
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
    ) { padding ->
        LazyColumn(
            state = list,
            contentPadding = PaddingValues(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            modifier = Modifier.padding(padding).fillMaxSize(),
        ) {
            if (notifications != null) item(key = "notifications") { PermissionRow(notifications) }
            items(waiting, key = { it.id }) { r ->
                RequestCard(
                    vm = vm,
                    request = r,
                    focused = r.id == focus,
                    noRoom = noRoom[r.id],
                    queues = settings.queues.map { it.name },
                    onAccept = { how -> accept(listOf(r.id), how) },
                    onChooseFolder = { folderFor = r.id },
                    onOptions = { vm.openRequest(r.id) },
                    onReject = { reject(listOf(r.id)) },
                    modifier = Modifier.animateItem(),
                )
            }
            if (waiting.isEmpty()) item(key = "empty") { NoRequests() }
            if (sent.isNotEmpty()) item(key = "sent") { Heading(Res.string.requests_sent) }
            items(sent, key = { "sent ${it.id}" }) { SentRow(vm.controller, it, Modifier.animateItem()) }
            if (answered.isNotEmpty()) item(key = "history") { Heading(Res.string.requests_history) }
            items(answered, key = { it.id }) { r ->
                AnsweredRow(r, onUndo = { scope.launch { vm.controller.restoreRequest(r.id) } }, modifier = Modifier.animateItem())
            }
        }
    }

    folderFor?.let { id ->
        platform.LocationChooser(
            hideDefault = settings.hideDefaultFolder,
            onChosen = { kind, ref ->
                folderFor = null
                accept(listOf(id), Plain.copy(kind = kind.name, dirRef = platform.resolveDirRef(kind, ref, settings.hideDefaultFolder)))
            },
            onDismiss = { folderFor = null },
        )
    }
    if (confirmRejectAll) AlertDialog(
        onDismissRequest = { confirmRejectAll = false },
        title = { Text(stringResource(Res.string.requests_reject_all_title)) },
        text = { Text(pluralStringResource(Res.plurals.requests_reject_all_desc, waiting.size, waiting.size)) },
        confirmButton = {
            TextButton(onClick = { confirmRejectAll = false; reject(waiting.map { it.id }) }) { Text(stringResource(Res.string.requests_reject_all)) }
        },
        dismissButton = { TextButton(onClick = { confirmRejectAll = false }) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@OptIn(ExperimentalFoundationApi::class, ExperimentalLayoutApi::class)
@Composable
private fun RequestCard(
    vm: MainViewModel,
    request: FfiRequest,
    focused: Boolean,
    noRoom: Long?,
    queues: List<String>,
    onAccept: (FfiAcceptHow) -> Unit,
    onChooseFolder: () -> Unit,
    onOptions: () -> Unit,
    onReject: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val links by produceState<FfiRequestLinks?>(null, request.id, request.receivedAt) { value = vm.controller.requestLinks(request.id) }
    var menu by remember { mutableStateOf(false) }
    val files = request.kind == "FILES"
    val options = { if (files) menu = true else onOptions() }
    val category = if (request.kind == "PAGE") FileCategory.VIDEO else FileNames.categoryOf(request.title)
    Card(
        modifier = modifier.fillMaxWidth().clip(CardDefaults.shape)
            .combinedClickable(onClick = options, onLongClick = { if (!request.choose) menu = true }),
        border = if (focused) BorderStroke(2.dp, MaterialTheme.colorScheme.primary) else null,
    ) {
        Column(Modifier.padding(start = 16.dp, top = 12.dp, bottom = 8.dp, end = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row {
                Icon(categoryIcon(category), null, Modifier.padding(top = 2.dp), tint = MaterialTheme.colorScheme.primary)
                Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                    val count = request.items.toInt()
                    Text(
                        if (files) pluralStringResource(Res.plurals.request_offer, count, request.sender, count) else request.title,
                        style = MaterialTheme.typography.titleSmall, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    )
                    val about = if (files) Format.bytes(links?.sizes.orEmpty().sumOf { it.toLong() }) else request.sender
                    Secondary("$about · ${formatDate(request.receivedAt)}")
                    if (request.hosts.isNotEmpty()) Secondary(request.hosts)
                }
                if (!request.choose) Box {
                    IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                    DropdownMenu(menu, onDismissRequest = { menu = false }) {
                        AcceptMenu(queues, onAccept = { menu = false; onAccept(it) }, onChooseFolder = { menu = false; onChooseFolder() })
                    }
                }
            }
            if (request.items > 1u || files) LinkNames(request, links)
            if (files) OfferNotes(request, noRoom)
            RequestNotes(request, listed = links?.listed == true)
            FlowRow(
                Modifier.fillMaxWidth().padding(end = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                itemVerticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = onReject) { Text(stringResource(Res.string.request_reject)) }
                if (request.choose) {
                    val text = if (request.kind == "TORRENT") Res.string.request_choose_files else Res.string.request_choose_quality
                    Button(onClick = onOptions) { Text(stringResource(text)) }
                } else {
                    TextButton(onClick = options) { Text(stringResource(Res.string.request_options)) }
                    Button(onClick = { onAccept(Plain) }) { Text(stringResource(Res.string.request_accept)) }
                }
            }
        }
    }
}

/** The other ways to accept a request. */
@Composable
private fun ColumnScope.AcceptMenu(queues: List<String>, onAccept: (FfiAcceptHow) -> Unit, onChooseFolder: () -> Unit) {
    DropdownMenuItem(text = { Text(stringResource(Res.string.request_accept_paused)) }, onClick = { onAccept(Plain.copy(paused = true)) })
    DropdownMenuItem(text = { Text(stringResource(Res.string.location_browse)) }, onClick = onChooseFolder)
    if (queues.isEmpty()) return
    HorizontalDivider()
    Text(
        stringResource(Res.string.request_accept_queue),
        style = MaterialTheme.typography.labelMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
    )
    DropdownMenuItem(text = { Text(stringResource(Res.string.add_queue_main)) }, onClick = { onAccept(Plain.copy(mainQueue = true)) })
    queues.forEach { name ->
        DropdownMenuItem(text = { Text(name) }, onClick = { onAccept(Plain.copy(queue = name)) })
    }
}

@Composable
private fun LinkNames(request: FfiRequest, links: FfiRequestLinks?) {
    var unfolded by rememberSaveable(request.id) { mutableStateOf(false) }
    val names = links?.names.orEmpty().let { if (unfolded) it else it.take(FOLDED_LINKS) }
    val more = request.items.toInt() - names.size
    Column(Modifier.padding(start = 36.dp, end = 8.dp)) {
        names.forEachIndexed { i, name ->
            val size = links?.sizes?.getOrNull(i)?.let { " · " + Format.bytes(it.toLong()) }.orEmpty()
            Text(name + size, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (names.isNotEmpty() && more > 0) {
            val text = pluralStringResource(if (request.kind == "FILES") Res.plurals.request_more_files else Res.plurals.request_more_links, more, more)
            if (unfolded) Secondary(text) else TextButton(onClick = { unfolded = true }) { Text(text) }
        }
    }
}

@Composable
private fun OfferNotes(request: FfiRequest, noRoom: Long?) = Column(Modifier.padding(start = 36.dp, end = 8.dp)) {
    val style = MaterialTheme.typography.bodySmall
    Text(stringResource(Res.string.request_offer_note, request.sender), style = style, color = MaterialTheme.colorScheme.onSurfaceVariant)
    if (noRoom != null) Text(stringResource(Res.string.request_no_room, Format.bytes(noRoom)), style = style, color = MaterialTheme.colorScheme.error)
}

/** The first file and how many come after it. */
@Composable
private fun offerTitle(title: String, files: Int): String =
    if (files > 1) title + " " + pluralStringResource(Res.plurals.request_more_files, files - 1, files - 1) else title

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RequestNotes(request: FfiRequest, listed: Boolean) {
    if (!request.cookies && !listed && !request.local) return
    val colors = MaterialTheme.colorScheme
    FlowRow(
        Modifier.padding(start = 36.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (request.cookies) Pill(stringResource(Res.string.request_cookies), colors.secondaryContainer, colors.onSecondaryContainer)
        if (listed) Pill(stringResource(Res.string.request_listed), colors.tertiaryContainer, colors.onTertiaryContainer)
        if (request.local) Pill(stringResource(Res.string.request_local), colors.errorContainer, colors.onErrorContainer)
    }
}

@Composable
private fun AnsweredRow(request: FfiRequest, onUndo: () -> Unit, modifier: Modifier = Modifier) {
    val state = when (request.state) {
        "ACCEPTED" -> Res.string.request_state_accepted
        "REJECTED" -> Res.string.request_state_rejected
        else -> Res.string.request_state_expired
    }
    val answeredAt = request.answeredAt ?: request.receivedAt
    val undo = request.state == "REJECTED" && System.currentTimeMillis() < answeredAt + UNDO_MS
    Row(modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
            Text(
                if (request.kind == "FILES") offerTitle(request.title, request.items.toInt()) else request.title,
                style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Secondary("${stringResource(state)} · ${request.sender} · ${formatDate(answeredAt)}")
        }
        if (undo) TextButton(onClick = onUndo) { Text(stringResource(Res.string.request_undo)) }
    }
}

@Composable
private fun Heading(text: StringResource) = Text(
    stringResource(text),
    style = MaterialTheme.typography.titleSmall,
    color = MaterialTheme.colorScheme.primary,
    modifier = Modifier.padding(start = 8.dp, top = 12.dp),
)

@Composable
private fun SentRow(controller: DownloadController, sent: FfiSent, modifier: Modifier = Modifier) {
    val late = sent.state == "QUEUED" && sent.tries > 0u
    val state = when (sent.state) {
        "QUEUED" -> if (late) Res.string.sent_late else Res.string.sent_sending
        "DELIVERED" -> Res.string.sent_delivered
        "ACCEPTED" -> Res.string.request_state_accepted
        "REJECTED" -> Res.string.request_state_rejected
        "EXPIRED" -> Res.string.sent_expired
        else -> when (sent.error) {
            "unpaired" -> Res.string.sent_unpaired
            "timeout" -> Res.string.sent_timeout
            "version" -> Res.string.sent_version
            else -> Res.string.sent_failed
        }
    }
    Column(modifier.fillMaxWidth().padding(start = 8.dp, top = 4.dp, bottom = 4.dp)) {
        Text(sent.title, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            "${sent.device} · ${stringResource(state)} · ${formatDate(sent.createdAt)}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (late) Row(Modifier.align(Alignment.End)) {
            TextButton(onClick = { controller.cancelSent(sent.id) }) { Text(stringResource(Res.string.action_cancel)) }
            TextButton(onClick = { controller.retrySent(sent.id) }) { Text(stringResource(Res.string.sent_retry)) }
        }
    }
}

@Composable
private fun Secondary(text: String) = Text(
    text,
    style = MaterialTheme.typography.bodySmall,
    color = MaterialTheme.colorScheme.onSurfaceVariant,
    maxLines = 1,
    overflow = TextOverflow.Ellipsis,
)

@Composable
private fun NoRequests() {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(Icons.Outlined.Inbox, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(stringResource(Res.string.requests_empty), style = MaterialTheme.typography.titleMedium)
        Text(
            stringResource(Res.string.requests_empty_desc),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
}
