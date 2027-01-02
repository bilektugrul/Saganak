package dev.saganak.ui

import dev.saganak.core.ffi.FfiTorrentLive
import androidx.compose.material.icons.outlined.SystemUpdate
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LocalContentColor
import androidx.compose.runtime.collectAsState
import kotlinx.coroutines.launch
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Insights
import androidx.compose.material.icons.automirrored.filled.Sort
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material.icons.filled.SelectAll
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Devices
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.SettingsBackupRestore
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.FolderOpen
import androidx.compose.material.icons.outlined.LinearScale
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.Shuffle
import androidx.compose.material.icons.outlined.SyncDisabled
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material.icons.outlined.Delete as DeleteOutlined
import androidx.compose.material.icons.outlined.DeleteForever
import androidx.compose.material.icons.outlined.RestoreFromTrash
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilledTonalButton
import androidx.compose.runtime.mutableIntStateOf
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material.icons.outlined.CheckBox
import androidx.compose.material.icons.outlined.Inbox
import androidx.compose.material.icons.outlined.InstallMobile
import androidx.compose.material.icons.automirrored.outlined.SendToMobile
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Link
import org.jetbrains.compose.resources.StringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.DeleteMode
import dev.saganak.core.LiveStats
import dev.saganak.core.notReached
import dev.saganak.core.sentIdOf
import dev.saganak.core.UpdateOffer
import dev.saganak.core.UpdateStage
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.ErrorKind
import dev.saganak.data.ListDensity
import dev.saganak.data.SortOrder
import dev.saganak.engine.FileCategory
import dev.saganak.engine.Format
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.UrlPatterns
import dev.saganak.ui.theme.LocalSettings
import java.text.DateFormat
import java.util.Date

private enum class MainBar { TITLE, SEARCH, SELECTION }

private const val BAR_FADE_MS = 150

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MainScreen(
    vm: MainViewModel,
    onOpenDetail: (Long) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenStats: () -> Unit,
    onOpenRequests: () -> Unit,
    onAdd: (String?) -> Unit,
) {
    val items by vm.visible.collectAsStateWithLifecycle()
    val all by vm.all.collectAsStateWithLifecycle()
    val listed by vm.listed.collectAsStateWithLifecycle()
    val sent by vm.controller.sent.collectAsStateWithLifecycle()
    val sending by vm.controller.sending.collectAsStateWithLifecycle()
    val deleted by vm.deleted.collectAsStateWithLifecycle()
    val live by vm.live.collectAsStateWithLifecycle()
    val torrentLive by vm.torrentLive.collectAsStateWithLifecycle()
    val holds by vm.controller.holds.collectAsStateWithLifecycle()
    val filter by vm.filter.collectAsStateWithLifecycle()
    val selection by vm.selection.collectAsStateWithLifecycle()
    val missing by vm.missing.collectAsStateWithLifecycle()
    val requests by vm.requests.collectAsStateWithLifecycle()
    val waiting = requests.count { it.waiting }
    // How many waited when the card was put off; it comes back once there are more.
    var putOff by rememberSaveable { mutableIntStateOf(0) }
    LaunchedEffect(waiting) { putOff = minOf(putOff, waiting) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            vm.checkMissing()
            vm.controller.refreshSent()
        }
    }
    val settings = LocalSettings.current
    val platform = LocalPlatformUi.current
    val onTop = LocalPageOnTop.current
    var locating by remember { mutableStateOf<Long?>(null) }
    val pickFile = platform.rememberFilePicker { ref, saf -> locating?.let { vm.relocate(it, ref, saf) }; locating = null }
    val locate = { id: Long -> locating = id; pickFile() }
    val selecting = selection.isNotEmpty()
    val withSent = selection.any { sentIdOf(it) != null }
    val inDeleted = filter.status == StatusFilter.DELETED
    val uri = LocalUriHandler.current

    var searching by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var sortMenu by remember { mutableStateOf(false) }
    var confirmDelete by remember { mutableStateOf<Set<Long>?>(null) }
    var confirmRestart by remember { mutableStateOf<Set<Long>?>(null) }
    var confirmPurge by remember { mutableStateOf<Set<Long>?>(null) }
    val sendTo = rememberDeviceSender(vm.controller, vm::clearSelection)
    val sendLabel = sendLabel(vm.controller)
    var confirmEmpty by remember { mutableStateOf(false) }
    var clipUrl by remember { mutableStateOf<String?>(null) }

    var permissionsFor by remember { mutableStateOf<PermissionsReason?>(null) }
    val missingPermissions = rememberMissingPermissions()
    LaunchedEffect(missingPermissions.isNotEmpty(), onTop) {
        if (onTop && missingPermissions.isNotEmpty() && !settings.permissionsPromptSeen) permissionsFor = PermissionsReason.STARTUP
    }
    val deleteFailedText = stringResource(Res.string.delete_failed_toast)
    LaunchedEffect(onTop) {
        if (!onTop) return@LaunchedEffect
        launch { vm.allDone.collect { if (it == "QUIT") platform.quitApp() } }
        vm.deleteFailures.collect {
            platform.toast(deleteFailedText)
            permissionsFor = PermissionsReason.DELETE
        }
    }
    LaunchedEffect(lifecycle, onTop, settings.checkUpdates) {
        if (onTop && settings.checkUpdates) lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { vm.lookForUpdate(platform.installed) }
    }
    val update by vm.update.collectAsStateWithLifecycle()
    val cantInstall = stringResource(Res.string.update_cant_open)
    fun install(path: String) {
        if (!platform.canInstallApks()) return vm.needInstallAccess(path)
        when (platform.installApk(path)) {
            InstallStart.OPENED -> {}
            InstallStart.GONE -> vm.resetUpdate()
            InstallStart.FAILED -> vm.failUpdate(cantInstall)
        }
    }
    fun takeUpdate(offer: UpdateOffer) {
        when (val stage = offer.stage) {
            is UpdateStage.Ready -> install(stage.path)
            is UpdateStage.Allow -> if (!platform.openInstallAccess()) vm.failUpdate(cantInstall)
            else -> vm.startUpdate(platform.updateDir, platform.installed)
        }
    }
    LaunchedEffect(lifecycle, onTop, update?.stage?.let { it::class }) {
        if (onTop) lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            if (platform.canInstallApks()) vm.installAccessGiven()
            vm.takeInstall()?.let { install(it) }
        }
    }
    val updateOpen by vm.updateOpen.collectAsStateWithLifecycle()
    LaunchedEffect(update == null) { if (update == null) vm.updateOpen.value = false }
    update?.let { offer ->
        if (onTop && updateOpen) UpdateDialog(offer, onUpdate = { takeUpdate(offer) }, onIgnore = { vm.ignoreUpdate() }, onClose = { vm.updateOpen.value = false })
    }
    val shareAsks by vm.shareAsks.collectAsStateWithLifecycle()
    if (onTop && shareAsks.isNotEmpty() && missingPermissions.isEmpty()) ShareAskSheet(vm, shareAsks)
    permissionsFor?.let { reason ->
        PermissionsDialog(missingPermissions, reason) {
            permissionsFor = null
            if (reason == PermissionsReason.STARTUP) vm.updateSettings { it.copy(permissionsPromptSeen = true) }
        }
    }

    LaunchedEffect(Unit) {
        vm.commands.collect {
            when (it) {
                MainViewModel.Command.DELETE_SELECTION -> vm.selection.value.takeIf { s -> s.isNotEmpty() }?.let { s -> confirmDelete = s }
                MainViewModel.Command.SEARCH -> searching = true
            }
        }
    }

    LaunchedEffect(inDeleted, deleted.isEmpty(), settings.keepDeleted) {
        if (inDeleted && deleted.isEmpty() && !settings.keepDeleted) vm.filter.value = filter.copy(status = StatusFilter.ALL)
    }

    val windowInfo = LocalWindowInfo.current
    LaunchedEffect(settings.clipboardDetection, onTop) {
        if (!onTop || !settings.clipboardDetection) return@LaunchedEffect
        snapshotFlow { windowInfo.isWindowFocused }.collect { focused ->
            if (!focused) return@collect
            val text = runCatching { platform.clipboardText() }.getOrNull().orEmpty()
            val url = UrlPatterns.extractUrls(text).firstOrNull()
            if (url != null && url != vm.prefs.lastClipboardUrl && vm.all.value.none { it.url == url }) clipUrl = url
        }
    }

    fun closeSearch() {
        searching = false
        vm.filter.value = filter.copy(query = "")
    }
    val unselected = if (searching) MainBar.SEARCH else MainBar.TITLE
    val bar = rememberBackTransition(
        state = if (selecting) MainBar.SELECTION else unselected,
        previous = if (selecting) unselected else MainBar.TITLE.takeIf { searching },
    ) { if (selecting) vm.clearSelection() else closeSearch() }
    var selectedCount by remember { mutableIntStateOf(selection.size) }
    if (selecting) selectedCount = selection.size

    val scroll = TopAppBarDefaults.pinnedScrollBehavior()
    Scaffold(
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            bar.AnimatedContent(transitionSpec = { fadeIn(tween(BAR_FADE_MS)) togetherWith fadeOut(tween(BAR_FADE_MS)) }) { shown ->
            if (shown == MainBar.SELECTION) {
                TopAppBar(
                    title = {
                        Text(
                            pluralStringResource(Res.plurals.selected_count, selectedCount, selectedCount),
                            style = MaterialTheme.typography.titleMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    },
                    navigationIcon = { IconButton(onClick = vm::clearSelection) { Icon(Icons.Default.Close, stringResource(Res.string.action_close)) } },
                    actions = {
                        if (inDeleted) {
                            IconButton(onClick = vm::selectAll) { Icon(Icons.Default.SelectAll, stringResource(Res.string.action_select_all)) }
                            IconButton(onClick = { vm.restore(selection); vm.clearSelection() }) { Icon(Icons.Outlined.RestoreFromTrash, stringResource(Res.string.action_restore)) }
                            IconButton(onClick = { confirmPurge = selection }) { Icon(Icons.Outlined.DeleteForever, stringResource(Res.string.action_delete_forever)) }
                            var more by remember { mutableStateOf(false) }
                            Box {
                                IconButton(onClick = { more = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                                DropdownMenu(expanded = more, onDismissRequest = { more = false }) {
                                    if (deleted.any { it.id in selection && it.fromDevice == null }) DropdownMenuItem(
                                        text = { Text(stringResource(Res.string.action_download_again)) },
                                        leadingIcon = { Icon(Icons.Default.Refresh, null) },
                                        onClick = { vm.downloadAgain(selection); vm.clearSelection(); more = false },
                                    )
                                    val one = deleted.singleOrNull { it.id in selection }.takeIf { selection.size == 1 }
                                    if (one != null) {
                                        if (one.fromDevice == null) DropdownMenuItem(
                                            text = { Text(stringResource(Res.string.action_copy_link)) },
                                            leadingIcon = { Icon(Icons.Outlined.Link, null) },
                                            onClick = { platform.copy(one.url); more = false },
                                        )
                                        one.options.referer?.let { page ->
                                            DropdownMenuItem(
                                                text = { Text(stringResource(Res.string.action_open_source_page)) },
                                                leadingIcon = { Icon(Icons.AutoMirrored.Filled.OpenInNew, null) },
                                                onClick = { uri.openUri(page); more = false },
                                            )
                                        }
                                    }
                                }
                            }
                        } else {
                            IconButton(onClick = { vm.resume(selection); vm.clearSelection() }) { Icon(Icons.Default.PlayArrow, stringResource(Res.string.action_resume)) }
                            IconButton(onClick = { vm.pause(selection); vm.clearSelection() }) { Icon(Icons.Default.Pause, stringResource(Res.string.action_pause)) }
                            IconButton(onClick = { confirmDelete = selection }) { Icon(Icons.Default.Delete, stringResource(Res.string.action_delete)) }
                            var more by remember { mutableStateOf(false) }
                            Box {
                                IconButton(onClick = { more = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                                DropdownMenu(expanded = more, onDismissRequest = { more = false }) {
                                    DropdownMenuItem(
                                        text = { Text(stringResource(Res.string.action_select_all)) },
                                        leadingIcon = { Icon(Icons.Default.SelectAll, null) },
                                        onClick = { vm.selectAll(); more = false },
                                    )
                                    if (all.any { it.id in selection && !it.givenOnce }) DropdownMenuItem(
                                        text = { Text(stringResource(Res.string.action_restart)) },
                                        leadingIcon = { Icon(Icons.Default.Refresh, null) },
                                        onClick = { confirmRestart = selection.filterTo(HashSet()) { sentIdOf(it) == null }; more = false },
                                    )
                                    if (sendLabel != null && !withSent && all.filter { it.id in selection }.all { it.isOneFile && it.id !in missing }) DropdownMenuItem(
                                        text = { Text(stringResource(Res.string.device_send_file)) },
                                        leadingIcon = { Icon(Icons.Outlined.Devices, null) },
                                        onClick = {
                                            val ids = selection
                                            more = false
                                            vm.askWhereTo(all.filter { it.id in ids }, vm::clearSelection)
                                        },
                                    )
                                    if (sendLabel != null && !withSent && all.none { it.id in selection && it.fromDevice != null }) DropdownMenuItem(
                                        text = { Text(sendLabel) },
                                        leadingIcon = { Icon(Icons.Outlined.Link, null) },
                                        onClick = {
                                            val ids = selection
                                            more = false
                                            sendTo { device -> vm.controller.sendDownloads(device, ids) }
                                        },
                                    )
                                }
                            }
                        }
                    },
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
                )
            } else {
                val search = shown == MainBar.SEARCH
                TopAppBar(
                    title = {
                        if (search) {
                            TextField(
                                value = filter.query,
                                onValueChange = { q -> vm.filter.value = filter.copy(query = q) },
                                placeholder = { Text(stringResource(Res.string.search_hint)) },
                                singleLine = true,
                                modifier = Modifier.fillMaxWidth(),
                                colors = TextFieldDefaults.colors(
                                    focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent,
                                    focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent,
                                ),
                            )
                        } else {
                            Text(stringResource(Res.string.app_name), fontWeight = FontWeight.SemiBold)
                        }
                    },
                    navigationIcon = {
                        if (search) IconButton(onClick = ::closeSearch) {
                            Icon(Icons.Default.Close, stringResource(Res.string.action_close))
                        }
                    },
                    actions = {
                        if (!search) RequestsButton(waiting, onOpenRequests)
                        if (!search) IconButton(onClick = { searching = true }) { Icon(Icons.Default.Search, stringResource(Res.string.action_search)) }
                        Box {
                            IconButton(onClick = { sortMenu = true }) { Icon(Icons.AutoMirrored.Filled.Sort, stringResource(Res.string.action_sort)) }
                            DropdownMenu(sortMenu, onDismissRequest = { sortMenu = false }) {
                                SortOrder.entries.forEach { order ->
                                    DropdownMenuItem(
                                        text = { Text(sortLabel(order)) },
                                        leadingIcon = { RadioButton(selected = settings.sortOrder == order, onClick = null) },
                                        onClick = { vm.updateSettings { it.copy(sortOrder = order, sortReversed = false) }; sortMenu = false },
                                    )
                                }
                                if (settings.sortOrder != SortOrder.DATE_DESC && settings.sortOrder != SortOrder.DATE_ASC) {
                                    HorizontalDivider()
                                    DropdownMenuItem(
                                        text = { Text(stringResource(Res.string.sort_reversed)) },
                                        leadingIcon = { Checkbox(checked = settings.sortReversed, onCheckedChange = null) },
                                        onClick = { vm.updateSettings { it.copy(sortReversed = !it.sortReversed) }; sortMenu = false },
                                    )
                                }
                            }
                        }
                        Box {
                            IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, stringResource(Res.string.action_more)) }
                            DropdownMenu(menu, onDismissRequest = { menu = false }) {
                                if (inDeleted && deleted.isNotEmpty()) DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.action_empty_deleted)) },
                                    leadingIcon = { Icon(Icons.Outlined.DeleteForever, null) },
                                    onClick = { confirmEmpty = true; menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.action_resume_all)) },
                                    leadingIcon = { Icon(Icons.Default.PlayArrow, null) },
                                    onClick = { vm.resumeAll(); menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.action_pause_all)) },
                                    leadingIcon = { Icon(Icons.Default.Pause, null) },
                                    onClick = { vm.pauseAll(); menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.collector_title)) },
                                    leadingIcon = { Icon(Icons.Default.Search, null) },
                                    onClick = { vm.collecting.value = ""; menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.action_clear_completed)) },
                                    leadingIcon = { Icon(Icons.Default.Delete, null) },
                                    onClick = {
                                        vm.delete(listed.filter { it.status == DownloadStatus.COMPLETED }.map { it.id }, DeleteMode.RECORD)
                                        menu = false
                                    },
                                )
                                val quitWhenDone = vm.whenDone.collectAsState().value == "QUIT"
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.when_done_quit)) },
                                    leadingIcon = { Checkbox(quitWhenDone, null) },
                                    onClick = { vm.setWhenDone(if (quitWhenDone) "NOTHING" else "QUIT"); menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.settings_stats)) },
                                    leadingIcon = { Icon(Icons.Outlined.Insights, null) },
                                    onClick = { onOpenStats(); menu = false },
                                )
                                DropdownMenuItem(
                                    text = { Text(stringResource(Res.string.settings)) },
                                    leadingIcon = { Icon(Icons.Default.Settings, null) },
                                    onClick = { onOpenSettings(); menu = false },
                                )
                            }
                        }
                    },
                    scrollBehavior = scroll,
                )
            }
            }
        },
        floatingActionButton = {
            if (!selecting && !inDeleted) ExtendedFloatingActionButton(
                onClick = { onAdd(null) },
                icon = { Icon(Icons.Default.Add, null) },
                text = { Text(stringResource(Res.string.action_add)) },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            AnimatedVisibility(update != null) {
                val offer = update
                if (offer != null) UpdateBanner(
                    offer = offer,
                    onUpdate = { takeUpdate(offer) },
                    onLater = { vm.putOffUpdate() },
                    onOpen = { vm.updateOpen.value = true },
                )
            }
            AnimatedVisibility(waiting > putOff) {
                RequestsBanner(waiting, onReview = onOpenRequests, onLater = { putOff = waiting })
            }
            AnimatedVisibility(clipUrl != null) {
                ClipboardBanner(
                    url = clipUrl.orEmpty(),
                    onDownload = { vm.prefs.lastClipboardUrl = clipUrl; onAdd(clipUrl); clipUrl = null },
                    onDismiss = { vm.prefs.lastClipboardUrl = clipUrl; clipUrl = null },
                )
            }
            sent.firstOrNull { it.notReached }?.let {
                NotReached(it.device, Modifier.padding(horizontal = 12.dp, vertical = 4.dp))
            }
            FilterRows(
                filter = filter,
                counts = if (inDeleted) deleted else listed,
                showDeleted = settings.keepDeleted || deleted.isNotEmpty() || inDeleted,
                onCategory = { vm.filter.value = filter.copy(category = it, between = null) },
                onBetween = {
                    val leave = it == Between.SENT && inDeleted
                    if (leave) vm.clearSelection()
                    vm.filter.value = filter.copy(category = null, between = it, status = if (leave) StatusFilter.ALL else filter.status)
                },
                onStatus = {
                    if ((it == StatusFilter.DELETED) != inDeleted) vm.clearSelection()
                    val between = filter.between.takeUnless { b -> it == StatusFilter.DELETED && b == Between.SENT }
                    vm.filter.value = filter.copy(status = it, between = between)
                },
            )
            if (inDeleted && deleted.isNotEmpty()) {
                Text(
                    pluralStringResource(Res.plurals.deleted_header, deleted.size, deleted.size),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp),
                )
            }
            if (items.isEmpty()) {
                EmptyState(Modifier.weight(1f).fillMaxWidth(), deleted = inDeleted, keepDeleted = settings.keepDeleted)
            } else {
                val gap = if (settings.density == ListDensity.COMPACT) 6.dp else 10.dp
                LazyColumn(
                    contentPadding = PaddingValues(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 96.dp),
                    verticalArrangement = Arrangement.spacedBy(gap),
                    modifier = Modifier.weight(1f),
                ) {
                    items(items, key = { it.id }) { item ->
                        val sentId = sentIdOf(item.id)
                        if (sentId != null) sent.firstOrNull { it.id == sentId }?.let {
                            SendRow(
                                vm = vm,
                                item = item,
                                sent = it,
                                now = sending[sentId],
                                selected = item.id in selection,
                                onOpenDetail = { onOpenDetail(item.id) },
                                onClick = { if (selecting) vm.toggleSelection(item.id) else onOpenDetail(item.id) },
                                onSelect = { vm.toggleSelection(item.id) },
                                onRemove = { confirmDelete = setOf(item.id) },
                                modifier = Modifier.animateItem(),
                            )
                        } else if (inDeleted) DownloadRow(
                            item = item,
                            live = null,
                            selected = item.id in selection,
                            onClick = { vm.toggleSelection(item.id) },
                            onLongClick = { vm.toggleSelection(item.id) },
                            menu = { close ->
                                DeletedRowMenu(
                                    vm = vm,
                                    item = item,
                                    onPurge = { confirmPurge = setOf(item.id) },
                                    close = close,
                                )
                            },
                            onPrimaryAction = { vm.restore(listOf(item.id)) },
                            modifier = Modifier.animateItem(),
                        ) else DownloadRow(
                            item = item,
                            live = live[item.id],
                            torrent = torrentLive[item.id],
                            hold = holds[item.id],
                            sender = senderName(vm.controller, item),
                            selected = item.id in selection,
                            missing = item.id in missing && item.status == DownloadStatus.COMPLETED,
                            onClick = { if (selecting) vm.toggleSelection(item.id) else onOpenDetail(item.id) },
                            onLongClick = { vm.toggleSelection(item.id) },
                            menu = { close ->
                                RowMenu(
                                    vm = vm,
                                    item = item,
                                    missing = item.id in missing && item.status == DownloadStatus.COMPLETED,
                                    held = heldColumns(holds[item.id]).isNotEmpty(),
                                    onLocate = { locate(item.id) },
                                    onOpenDetail = { onOpenDetail(item.id) },
                                    onSelect = { vm.toggleSelection(item.id) },
                                    onRestart = { confirmRestart = setOf(item.id) },
                                    onDelete = { confirmDelete = setOf(item.id) },
                                    onSend = { sendTo { device -> vm.controller.sendDownloads(device, listOf(item.id)) } },
                                    onSendFile = { vm.askWhereTo(listOf(item)) },
                                    close = close,
                                )
                            },
                            onPrimaryAction = {
                                when {
                                    item.status == DownloadStatus.COMPLETED && item.id in missing -> locate(item.id)
                                    item.status == DownloadStatus.COMPLETED -> platform.showInFolder(item)
                                    item.status.canPause -> vm.pause(listOf(item.id))
                                    else -> vm.resume(listOf(item.id))
                                }
                            },
                            modifier = Modifier.animateItem(),
                        )
                    }
                }
            }
        }
    }

    confirmDelete?.let { ids ->
        if (ids.all { sentIdOf(it) != null }) RemoveSentDialog(
            onConfirm = {
                vm.delete(ids, DeleteMode.RECORD)
                vm.clearSelection()
                confirmDelete = null
            },
            onDismiss = { confirmDelete = null },
        ) else DeleteDialog(
            count = ids.size,
            withSent = ids.any { sentIdOf(it) != null },
            onConfirm = { mode ->
                vm.delete(ids, mode)
                vm.clearSelection()
                confirmDelete = null
            },
            onDismiss = { confirmDelete = null },
        )
    }
    confirmPurge?.let { ids ->
        AlertDialog(
            onDismissRequest = { confirmPurge = null },
            icon = { Icon(Icons.Outlined.DeleteForever, null) },
            title = { Text(pluralStringResource(Res.plurals.purge_title, ids.size, ids.size)) },
            text = { Text(stringResource(Res.string.purge_desc)) },
            confirmButton = {
                TextButton(onClick = { vm.purge(ids); vm.clearSelection(); confirmPurge = null }) { Text(stringResource(Res.string.action_delete_forever)) }
            },
            dismissButton = { TextButton(onClick = { confirmPurge = null }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
    if (confirmEmpty) {
        AlertDialog(
            onDismissRequest = { confirmEmpty = false },
            icon = { Icon(Icons.Outlined.DeleteForever, null) },
            title = { Text(stringResource(Res.string.empty_deleted_title)) },
            text = { Text(pluralStringResource(Res.plurals.empty_deleted_desc, deleted.size, deleted.size)) },
            confirmButton = {
                TextButton(onClick = { vm.emptyDeleted(); vm.clearSelection(); confirmEmpty = false }) { Text(stringResource(Res.string.action_empty)) }
            },
            dismissButton = { TextButton(onClick = { confirmEmpty = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
    confirmRestart?.let { ids ->
        val all by vm.all.collectAsStateWithLifecycle()
        val live by vm.live.collectAsStateWithLifecycle()
        RestartDialog(
            count = ids.size,
            lostBytes = all.filter { it.id in ids }.sumOf { live[it.id]?.downloaded ?: it.downloadedBytes },
            onConfirm = {
                vm.restart(ids)
                vm.clearSelection()
                confirmRestart = null
            },
            onDismiss = { confirmRestart = null },
        )
    }
}

@Composable
fun sortLabel(order: SortOrder) = stringResource(
    when (order) {
        SortOrder.DATE_DESC -> Res.string.sort_newest
        SortOrder.DATE_ASC -> Res.string.sort_oldest
        SortOrder.NAME -> Res.string.sort_name
        SortOrder.SIZE -> Res.string.sort_size
        SortOrder.PROGRESS -> Res.string.sort_progress
    }
)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun UpdateBanner(offer: UpdateOffer, onUpdate: () -> Unit, onLater: () -> Unit, onOpen: () -> Unit) {
    val stage = offer.stage
    val busy = stage is UpdateStage.Downloading
    val changes = offer.changes ?: 0
    Card(
        onClick = onOpen,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = if (busy) 12.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Outlined.SystemUpdate, null)
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(updateTitle(offer), style = MaterialTheme.typography.labelLarge)
                if (changes > 0) Text(pluralStringResource(Res.plurals.update_changes, changes, changes), style = MaterialTheme.typography.bodySmall)
                Text(
                    when (stage) {
                        UpdateStage.Idle -> stringResource(Res.string.update_hint)
                        is UpdateStage.Downloading -> stringResource(Res.string.update_downloading_percent, stage.percent)
                        is UpdateStage.Failed -> stage.message
                        is UpdateStage.Allow -> stringResource(Res.string.update_allow_card)
                        is UpdateStage.Ready -> stringResource(Res.string.update_ready)
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = if (stage is UpdateStage.Failed) MaterialTheme.colorScheme.error else Color.Unspecified,
                )
            }
            if (stage is UpdateStage.Downloading) {
                CircularProgressIndicator(progress = { stage.percent / 100f }, modifier = Modifier.size(20.dp), strokeWidth = 2.dp)
            }
        }
        if (!busy) {
            val colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current)
            FlowRow(Modifier.padding(start = 40.dp, end = 8.dp, bottom = 4.dp)) {
                TextButton(onClick = onOpen, colors = colors) { Text(stringResource(Res.string.update_what_changed)) }
                TextButton(onClick = onLater, colors = colors) { Text(stringResource(Res.string.update_later)) }
                TextButton(onClick = onUpdate, colors = colors) { Text(stringResource(updateAction(stage))) }
            }
        }
    }
}

@Composable
internal fun updateTitle(offer: UpdateOffer): String {
    val build = offer.release.build
    return if (build != null) stringResource(Res.string.update_build_available, build.commit.take(7)) else stringResource(Res.string.update_available, offer.release.version)
}

/** What the main button of the offer does at [stage]. */
internal fun updateAction(stage: UpdateStage): StringResource = when (stage) {
    is UpdateStage.Allow -> Res.string.update_allow
    is UpdateStage.Ready -> Res.string.update_install_now
    else -> Res.string.update_install
}

@Composable
private fun RequestsButton(waiting: Int, onClick: () -> Unit) {
    val label = if (waiting > 0) stringResource(Res.string.requests_open, waiting) else stringResource(Res.string.requests_title)
    IconButton(onClick = onClick) {
        BadgedBox(badge = { if (waiting > 0) Badge { Text("$waiting") } }) { Icon(Icons.Outlined.Inbox, label) }
    }
}

@Composable
private fun RequestsBanner(waiting: Int, onReview: () -> Unit, onLater: () -> Unit) {
    Card(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.primaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, top = 8.dp, bottom = 8.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Outlined.Inbox, null)
            Text(
                pluralStringResource(Res.plurals.requests_banner, waiting, waiting),
                style = MaterialTheme.typography.labelLarge,
                modifier = Modifier.weight(1f).padding(horizontal = 12.dp),
            )
            val colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current)
            TextButton(onClick = onLater, colors = colors) { Text(stringResource(Res.string.update_later)) }
            TextButton(onClick = onReview, colors = colors) { Text(stringResource(Res.string.requests_review)) }
        }
    }
}

@Composable
private fun ClipboardBanner(url: String, onDownload: () -> Unit, onDismiss: () -> Unit) {
    Card(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer),
    ) {
        Row(Modifier.padding(start = 16.dp, top = 8.dp, bottom = 8.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Icons.Default.ContentPaste, null)
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                Text(stringResource(Res.string.clipboard_found), style = MaterialTheme.typography.labelLarge)
                Text(url, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
            }
            val colors = ButtonDefaults.textButtonColors(contentColor = LocalContentColor.current)
            TextButton(onClick = onDismiss, colors = colors) { Text(stringResource(Res.string.action_ignore)) }
            TextButton(onClick = onDownload, colors = colors) { Text(stringResource(Res.string.action_download)) }
        }
    }
}

@Composable
private fun FilterRows(
    filter: ListFilter,
    counts: List<DownloadItem>,
    showDeleted: Boolean,
    onCategory: (FileCategory?) -> Unit,
    onBetween: (Between?) -> Unit,
    onStatus: (StatusFilter) -> Unit,
) {
    val present = remember(counts) { counts.filter { sentIdOf(it.id) == null }.map { it.category }.toSet() }
    val between = remember(counts) {
        buildSet {
            if (counts.any { sentIdOf(it.id) != null }) add(Between.SENT)
            if (counts.any { it.fromDevice != null }) add(Between.RECEIVED)
        }
    }
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            FilterChip(selected = filter.category == null && filter.between == null, onClick = { onCategory(null) }, label = { Text(categoryLabel(null)) })
        }
        items(Between.entries.filter { it in between || it == filter.between }) { b ->
            FilterChip(
                selected = filter.between == b,
                onClick = { onBetween(if (filter.between == b) null else b) },
                label = { Text(stringResource(if (b == Between.SENT) Res.string.filter_sent else Res.string.filter_received)) },
                leadingIcon = { Icon(if (b == Between.SENT) Icons.AutoMirrored.Outlined.SendToMobile else Icons.Outlined.InstallMobile, null, Modifier.size(18.dp)) },
            )
        }
        items(FileCategory.entries.filter { it in present || it == filter.category }) { cat ->
            FilterChip(
                selected = filter.category == cat,
                onClick = { onCategory(if (filter.category == cat) null else cat) },
                label = { Text(categoryLabel(cat)) },
                leadingIcon = { Icon(categoryIcon(cat), null, Modifier.size(18.dp)) },
            )
        }
    }
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier.padding(bottom = 4.dp),
    ) {
        items(StatusFilter.entries.filter { it != StatusFilter.DELETED || showDeleted }) { s ->
            FilterChip(
                selected = filter.status == s,
                onClick = { onStatus(s) },
                leadingIcon = if (s == StatusFilter.DELETED) {
                    { Icon(Icons.Outlined.DeleteOutlined, null, Modifier.size(18.dp)) }
                } else null,
                label = {
                    Text(
                        stringResource(
                            when (s) {
                                StatusFilter.ALL -> Res.string.filter_all
                                StatusFilter.ACTIVE -> Res.string.filter_active
                                StatusFilter.COMPLETED -> Res.string.filter_completed
                                StatusFilter.PAUSED -> Res.string.filter_paused
                                StatusFilter.FAILED -> Res.string.filter_failed
                                StatusFilter.TORRENTS -> Res.string.filter_torrents
                                StatusFilter.DELETED -> Res.string.filter_deleted
                            }
                        )
                    )
                },
            )
        }
    }
}

@Composable
private fun EmptyState(modifier: Modifier, deleted: Boolean, keepDeleted: Boolean) {
    Column(modifier.padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Icon(if (deleted) Icons.Outlined.DeleteOutlined else Icons.Outlined.CloudDownload, null, Modifier.size(72.dp), tint = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(16.dp))
        Text(stringResource(if (deleted) Res.string.deleted_empty_title else Res.string.empty_title), style = MaterialTheme.typography.titleMedium)
        Spacer(Modifier.height(4.dp))
        Text(
            stringResource(
                when {
                    !deleted -> Res.string.empty_text
                    keepDeleted -> Res.string.deleted_empty_desc
                    else -> Res.string.deleted_empty_off
                }
            ),
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** What a row shows of something that goes between devices. */
class RowLook(
    val icon: ImageVector,
    /** How it stands, and the device. */
    val state: String,
    val about: String,
    /** The button; null for one that opens the menu. */
    val action: ImageVector?,
    val progress: Boolean,
    val failed: Boolean,
)

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun DownloadRow(
    item: DownloadItem,
    live: LiveStats?,
    selected: Boolean,
    onClick: () -> Unit,
    onLongClick: () -> Unit,
    onPrimaryAction: () -> Unit,
    modifier: Modifier = Modifier,
    missing: Boolean = false,
    torrent: FfiTorrentLive? = null,
    hold: List<String>? = null,
    sender: String? = null,
    look: RowLook? = null,
    menu: (@Composable ColumnScope.(close: () -> Unit) -> Unit)? = null,
) {
    val settings = LocalSettings.current
    val compact = settings.density == ListDensity.COMPACT
    val colors = MaterialTheme.colorScheme
    val downloaded = downloadedOf(item, live)
    val total = totalOf(item, live)
    val gone = item.deletedAt != null
    val held = heldText(hold)
    // On desktop a right click opens a context menu next to the pointer, as in Windows; on the phone a long press selects.
    val contextMenu = menu != null && LocalPlatformUi.current.desktop
    var menuOpen by remember { mutableStateOf(false) }
    val between = look != null || item.fromDevice != null
    val opensMenu = menu != null && !gone && !missing &&
        if (look != null) look.action == null else item.fromDevice != null && item.status == DownloadStatus.COMPLETED
    var menuAt by remember { mutableStateOf<Offset?>(null) }
    val secondary = if (contextMenu) Modifier.onSecondaryClickAt { menuAt = it } else Modifier.onSecondaryClick(onLongClick)
    Box(modifier) {
    menuAt?.let { at ->
        Box(Modifier.offset { IntOffset(at.x.toInt(), at.y.toInt()) }.size(0.dp)) {
            DropdownMenu(expanded = true, onDismissRequest = { menuAt = null }) { menu!!.invoke(this) { menuAt = null } }
        }
    }
    Card(
        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.large).then(secondary).combinedClickable(onClick = onClick, onLongClick = onLongClick),
        colors = CardDefaults.cardColors(containerColor = if (selected) colors.secondaryContainer else colors.surfaceContainerLow),
        shape = MaterialTheme.shapes.large,
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = if (compact) 8.dp else 14.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Surface(
                    shape = CircleShape,
                    color = if (selected || between) colors.primary else colors.primaryContainer,
                    contentColor = if (selected || between) colors.onPrimary else colors.onPrimaryContainer,
                    modifier = Modifier.size(if (compact) 34.dp else 42.dp),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        val icon = look?.icon ?: if (item.fromDevice != null) Icons.Outlined.InstallMobile else categoryIcon(item.category)
                        Icon(if (selected) Icons.Default.Check else icon, null, Modifier.size(if (compact) 18.dp else 22.dp))
                    }
                }
                Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                    Text(
                        item.fileName.ifBlank { item.url },
                        color = if (gone) colors.onSurfaceVariant else Color.Unspecified,
                        style = if (compact) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.titleSmall,
                        maxLines = if (compact) 1 else 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.height(2.dp))
                    val state = look?.state ?: sender?.takeUnless { gone || missing }?.let { receivedLabel(item, it) }
                    if (state != null) Text(state, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        when {
                            look != null -> look.about
                            gone -> deletedSubtitle(item)
                            missing -> Format.bytes(item.totalBytes) + " · " + stringResource(Res.string.file_missing)
                            held != null -> heldSubtitle(item, held, downloaded, total)
                            else -> torrentSubtitle(item, torrent, downloaded, total) ?: subtitle(item, live, downloaded, total, sender != null)
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = if (look?.failed ?: (!gone && (item.status == DownloadStatus.FAILED || missing))) colors.error else colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Box {
                if (opensMenu) DropdownMenu(menuOpen, onDismissRequest = { menuOpen = false }) { menu!!.invoke(this) { menuOpen = false } }
                IconButton(onClick = { if (opensMenu) menuOpen = true else onPrimaryAction() }) {
                    Icon(
                        when {
                            opensMenu -> Icons.Default.MoreVert
                            look?.action != null -> look.action
                            gone -> Icons.Outlined.RestoreFromTrash
                            missing -> Icons.Default.Search
                            item.status == DownloadStatus.COMPLETED -> Icons.Outlined.FolderOpen
                            live?.recording == true -> Icons.Default.Stop
                            item.status.canPause -> Icons.Default.Pause
                            item.status == DownloadStatus.FAILED -> Icons.Default.Refresh
                            else -> Icons.Default.PlayArrow
                        },
                        contentDescription = if (opensMenu) stringResource(Res.string.action_more) else null,
                    )
                }
                }
            }
            if (look?.progress ?: (item.status != DownloadStatus.COMPLETED && !gone)) {
                Spacer(Modifier.height(if (compact) 6.dp else 10.dp))
                val segments = live?.segments ?: item.segmentStates
                if (settings.showSegmentMap && !compact && segments.size > 1 && total > 0) {
                    SegmentMap(segments, total, Modifier.fillMaxWidth().height(6.dp))
                } else if (total > 0 || !item.status.isRunning) {
                    LinearProgressIndicator(
                        progress = { if (total > 0) (downloaded.toFloat() / total).coerceIn(0f, 1f) else 0f },
                        modifier = Modifier.fillMaxWidth(),
                        drawStopIndicator = {},
                    )
                } else {
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
            val single = item.singleReason() != null && item.status != DownloadStatus.COMPLETED
            val badges = single || item.resumeSupport == ResumeSupport.NOT_SUPPORTED && item.status != DownloadStatus.COMPLETED ||
                item.errorKind == ErrorKind.CHECKSUM_MISMATCH || item.status == DownloadStatus.SCHEDULED || missing
            if (badges && !compact && !gone) {
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (single) {
                        Pill(stringResource(Res.string.badge_single), colors.secondaryContainer, colors.onSecondaryContainer, Icons.Outlined.LinearScale)
                    }
                    if (item.resumeSupport == ResumeSupport.NOT_SUPPORTED && item.status != DownloadStatus.COMPLETED) {
                        Pill(stringResource(Res.string.badge_no_resume), colors.errorContainer, colors.onErrorContainer, Icons.Outlined.SyncDisabled)
                    }
                    if (missing) {
                        Pill(stringResource(Res.string.badge_file_missing), colors.errorContainer, colors.onErrorContainer, Icons.Outlined.WarningAmber)
                    }
                    if (item.errorKind == ErrorKind.CHECKSUM_MISMATCH) {
                        Pill(stringResource(Res.string.badge_checksum_bad), colors.errorContainer, colors.onErrorContainer, Icons.Outlined.ErrorOutline)
                    }
                    if (item.status == DownloadStatus.SCHEDULED) {
                        Pill(
                            DateFormat.getDateTimeInstance(DateFormat.SHORT, DateFormat.SHORT).format(Date(item.scheduledAt)),
                            colors.tertiaryContainer, colors.onTertiaryContainer, Icons.Outlined.Schedule,
                        )
                    }
                }
            }
        }
    }
    }
}

@Composable
private fun ColumnScope.RowMenu(
    vm: MainViewModel,
    item: DownloadItem,
    missing: Boolean,
    held: Boolean,
    onLocate: () -> Unit,
    onOpenDetail: () -> Unit,
    onSelect: () -> Unit,
    onRestart: () -> Unit,
    onDelete: () -> Unit,
    onSend: () -> Unit,
    onSendFile: () -> Unit,
    close: () -> Unit,
) {
    val platform = LocalPlatformUi.current
    @Composable
    fun entry(text: String, icon: ImageVector, action: () -> Unit) = DropdownMenuItem(
        text = { Text(text, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        leadingIcon = { Icon(icon, null) },
        onClick = { close(); action() },
    )
    @Composable
    fun entry(text: StringResource, icon: ImageVector, action: () -> Unit) = entry(stringResource(text), icon, action)
    if (missing) {
        entry(Res.string.action_find_file, Icons.Default.Search, onLocate)
    } else if (item.status == DownloadStatus.COMPLETED) {
        entry(Res.string.action_open, Icons.AutoMirrored.Filled.OpenInNew) { platform.open(item) }
        entry(Res.string.action_show_in_folder, Icons.Outlined.FolderOpen) { platform.showInFolder(item) }
    } else if (item.status.canPause) {
        entry(if (item.status.isSeeding) Res.string.torrent_stop_sharing else Res.string.action_pause, Icons.Default.Pause) { vm.pause(listOf(item.id)) }
    } else {
        entry(Res.string.action_resume, Icons.Default.PlayArrow) { vm.resume(listOf(item.id)) }
    }
    if (held && item.status == DownloadStatus.WAITING_NETWORK) {
        entry(Res.string.action_run_anyway, Icons.Outlined.Download) { vm.controller.runOnAnyNetwork(listOf(item.id)) }
    }
    if (item.followsOwnRule) entry(Res.string.action_follow_rule, Icons.Outlined.SettingsBackupRestore) { vm.controller.followNetworkRules(item.id) }
    val torrents = vm.controller.torrents
    if (item.isTorrent) {
        if (item.status == DownloadStatus.COMPLETED) entry(Res.string.torrent_share_now, Icons.Default.PlayArrow) { vm.resume(listOf(item.id)) }
        if (!item.status.isSeeding) entry(Res.string.torrent_force_start, Icons.Default.PlayArrow) { vm.forceTorrents(listOf(item.id)) }
        if (!item.status.isSeeding && item.status != DownloadStatus.COMPLETED) {
            val inOrder = item.torrent?.inOrder == true
            entry(if (inOrder) Res.string.torrent_any_order else Res.string.torrent_in_order, if (inOrder) Icons.Outlined.Shuffle else Icons.Outlined.LinearScale) {
                torrents.setTorrentsInOrder(listOf(item.id), !inOrder)
            }
        }
        entry(Res.string.torrent_recheck, Icons.Default.Refresh) { vm.recheckConfirm.value = item.id }
        entry(Res.string.torrent_copy_magnet, Icons.Outlined.Link) { torrents.torrentMagnet(item.id, false)?.let(platform::copy) }
    } else {
        if (!item.givenOnce) entry(if (missing) Res.string.action_download_again else Res.string.action_restart, Icons.Default.Refresh, onRestart)
        if (item.fromDevice == null) entry(Res.string.action_copy_link, Icons.Outlined.Link) { platform.copy(item.url) }
    }
    sendLabel(vm.controller)?.let {
        if (item.isOneFile && !missing) entry(Res.string.device_send_file, Icons.Outlined.Devices, onSendFile)
        if (item.fromDevice == null) entry(it, Icons.Outlined.Link, onSend)
    }
    if (item.status == DownloadStatus.QUEUED) {
        entry(Res.string.queue_move_top, Icons.Default.KeyboardArrowUp) { torrents.moveInQueue(listOf(item.id), "TOP") }
        entry(Res.string.queue_move_bottom, Icons.Default.KeyboardArrowDown) { torrents.moveInQueue(listOf(item.id), "BOTTOM") }
    }
    HorizontalDivider()
    entry(Res.string.action_details, Icons.Outlined.Info, onOpenDetail)
    entry(Res.string.action_select, Icons.Outlined.CheckBox, onSelect)
    HorizontalDivider()
    entry(Res.string.action_delete, Icons.Default.Delete, onDelete)
}

@Composable
private fun ColumnScope.DeletedRowMenu(vm: MainViewModel, item: DownloadItem, onPurge: () -> Unit, close: () -> Unit) {
    val platform = LocalPlatformUi.current
    val uri = LocalUriHandler.current
    @Composable
    fun entry(text: StringResource, icon: ImageVector, action: () -> Unit) = DropdownMenuItem(
        text = { Text(stringResource(text)) },
        leadingIcon = { Icon(icon, null) },
        onClick = { close(); action() },
    )
    entry(Res.string.action_restore, Icons.Outlined.RestoreFromTrash) { vm.restore(listOf(item.id)) }
    if (item.fromDevice == null) entry(Res.string.action_download_again, Icons.Default.Refresh) { vm.downloadAgain(listOf(item.id)) }
    if (item.fromDevice == null) entry(Res.string.action_copy_link, Icons.Outlined.Link) { platform.copy(item.url) }
    item.options.referer?.let { page -> entry(Res.string.action_open_source_page, Icons.AutoMirrored.Filled.OpenInNew) { uri.openUri(page) } }
    HorizontalDivider()
    entry(Res.string.action_select, Icons.Outlined.CheckBox) { vm.toggleSelection(item.id) }
    HorizontalDivider()
    entry(Res.string.action_delete_forever, Icons.Outlined.DeleteForever, onPurge)
}

@Composable
private fun deletedSubtitle(item: DownloadItem): String = buildString {
    append(stringResource(Res.string.deleted_on, DateFormat.getDateInstance(DateFormat.SHORT).format(Date(item.deletedAt ?: 0))))
    if (item.totalBytes > 0) append(" · ").append(Format.bytes(item.totalBytes))
    append(" · ").append(
        if (item.status == DownloadStatus.COMPLETED) statusLabel(item.status) else stringResource(Res.string.deleted_unfinished)
    )
    if (item.fileRef != null) append(" · ").append(stringResource(Res.string.deleted_file_kept))
}

@Composable
private fun heldSubtitle(item: DownloadItem, networks: String, downloaded: Long, total: Long): String {
    if (item.status == DownloadStatus.COMPLETED) return stringResource(Res.string.rule_holds_sharing, networks)
    val size = if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded)
    return "$size · ${stringResource(Res.string.rule_holds, networks)}"
}

@Composable
private fun torrentSubtitle(item: DownloadItem, t: FfiTorrentLive?, downloaded: Long, total: Long): String? {
    t ?: return null
    val size = if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded)
    val peers = stringResource(Res.string.torrent_peers, t.peers.toInt())
    return when {
        t.checking >= 0 -> stringResource(if (item.status == DownloadStatus.MOVING) Res.string.torrent_moving else Res.string.torrent_checking, t.checking / 10)
        item.status == DownloadStatus.METADATA -> statusLabel(item.status) + " · " + peers
        t.waiting != null -> statusLabel(DownloadStatus.WAITING_NETWORK)
        item.status == DownloadStatus.DOWNLOADING && t.stalled -> "$size · ${stringResource(Res.string.torrent_stalled)} · $peers"
        item.status == DownloadStatus.DOWNLOADING -> buildString {
            append(size)
            if (t.down > 0u) append(" · ↓ ").append(speedText(t.down.toLong()))
            if (t.up > 0u) append(" · ↑ ").append(speedText(t.up.toLong()))
            append(" · ").append(peers)
        }
        item.status == DownloadStatus.SEEDING -> buildString {
            append(Format.bytes(total)).append(" · ").append(statusLabel(item.status))
            if (t.up > 0u) append(" · ↑ ").append(speedText(t.up.toLong()))
            append(" · ").append(stringResource(Res.string.torrent_ratio, "${t.ratioPercent / 100u}.${(t.ratioPercent % 100u).toString().padStart(2, '0')}"))
        }
        else -> null
    }
}

@Composable
private fun subtitle(item: DownloadItem, live: LiveStats?, downloaded: Long, total: Long, fromDevice: Boolean): String {
    val size = if (total > 0) "${Format.bytes(downloaded)} / ${Format.bytes(total)}" else Format.bytes(downloaded)
    return when (item.status) {
        DownloadStatus.DOWNLOADING -> if (live?.recording == true) {
            stringResource(Res.string.live_recording, Format.clock(live.recordingMs)) + " · $size · " + speedText(live.speed)
        } else buildString {
            append(size)
            if (live != null) {
                append(" · ").append(speedText(live.speed))
                if (live.eta >= 0 && !fromDevice) append(" · ").append(durationText(live.eta))
                if (live.connections > 0 && !fromDevice) append(" · ").append(pluralStringResource(Res.plurals.connections, live.connections, live.connections))
            }
        }
        DownloadStatus.COMPLETED -> Format.bytes(item.totalBytes) + if (fromDevice) "" else " · " + statusLabel(item.status)
        DownloadStatus.FAILED -> failureLabel(item)
        DownloadStatus.PAUSED -> if (item.errorKind != null) failureLabel(item) else if (fromDevice) size else "$size · ${statusLabel(item.status)}"
        else -> if (fromDevice) size else "$size · ${statusLabel(item)}"
    }
}

@Composable
fun DeleteDialog(count: Int, onConfirm: (DeleteMode) -> Unit, onDismiss: () -> Unit, withSent: Boolean = false) {
    val default = LocalSettings.current.deleteMode
    val keeps = LocalSettings.current.keepDeleted
    var mode by remember { mutableStateOf(default) }
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Default.Delete, null) },
        title = { Text(pluralStringResource(Res.plurals.delete_title, count, count)) },
        text = {
            Column {
                for (m in DeleteMode.entries) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small)
                            .combinedClickable(onClick = { mode = m }).padding(vertical = 4.dp),
                    ) {
                        RadioButton(selected = mode == m, onClick = { mode = m })
                        Spacer(Modifier.width(4.dp))
                        Column {
                            Text(stringResource(deleteModeTitle(m)), style = MaterialTheme.typography.bodyLarge)
                            Text(stringResource(deleteModeDesc(m)), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                if (withSent) {
                    Spacer(Modifier.height(8.dp))
                    Text(stringResource(Res.string.delete_sent_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (keeps && mode != DeleteMode.FILES) {
                    Spacer(Modifier.height(8.dp))
                    Text(stringResource(Res.string.delete_keeps_note), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        },
        confirmButton = { TextButton(onClick = { onConfirm(mode) }) { Text(stringResource(Res.string.action_delete)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

fun deleteModeTitle(m: DeleteMode) = when (m) {
    DeleteMode.RECORD -> Res.string.delete_mode_record
    DeleteMode.RECORD_AND_FILES -> Res.string.delete_mode_both
    DeleteMode.FILES -> Res.string.delete_mode_files
}

fun deleteModeDesc(m: DeleteMode) = when (m) {
    DeleteMode.RECORD -> Res.string.delete_mode_record_desc
    DeleteMode.RECORD_AND_FILES -> Res.string.delete_mode_both_desc
    DeleteMode.FILES -> Res.string.delete_mode_files_desc
}

/** Asks for confirmation, saying the downloaded data will be deleted, before restarting from the start. */
@Composable
fun RestartDialog(count: Int, lostBytes: Long, onConfirm: () -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        icon = { Icon(Icons.Default.Refresh, null) },
        title = { Text(pluralStringResource(Res.plurals.restart_title, count, count)) },
        text = {
            Text(
                if (lostBytes > 0) stringResource(Res.string.restart_desc, Format.bytes(lostBytes))
                else stringResource(Res.string.restart_desc_none)
            )
        },
        confirmButton = { TextButton(onClick = onConfirm) { Text(stringResource(Res.string.action_restart)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

/** Asks for confirmation, saying progress will be lost, before pausing a download that can't resume. */
@Composable
fun PauseConfirmDialog(vm: MainViewModel) {
    val ids by vm.pauseConfirm.collectAsStateWithLifecycle()
    val pending = ids ?: return
    val all by vm.all.collectAsStateWithLifecycle()
    val live by vm.live.collectAsStateWithLifecycle()
    val items = all.filter { it.id in pending }
    val lost = items.sumOf { live[it.id]?.downloaded ?: it.downloadedBytes }
    AlertDialog(
        onDismissRequest = { vm.pauseConfirm.value = null },
        icon = { Icon(Icons.Outlined.SyncDisabled, null) },
        title = { Text(stringResource(Res.string.pause_confirm_title)) },
        text = {
            Column {
                Text(pluralStringResource(Res.plurals.pause_confirm_text, items.size, items.size, Format.bytes(lost)))
                if (items.size == 1) {
                    Spacer(Modifier.height(8.dp))
                    Text(items[0].fileName, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
                }
            }
        },
        confirmButton = { TextButton(onClick = vm::confirmPause) { Text(stringResource(Res.string.pause_confirm_yes)) } },
        dismissButton = { TextButton(onClick = { vm.pauseConfirm.value = null }) { Text(stringResource(Res.string.pause_confirm_no)) } },
    )
}

@Composable
fun RecheckConfirmDialog(vm: MainViewModel) {
    val id = vm.recheckConfirm.collectAsStateWithLifecycle().value ?: return
    val all by vm.all.collectAsStateWithLifecycle()
    val item = all.find { it.id == id } ?: return
    AlertDialog(
        onDismissRequest = { vm.recheckConfirm.value = null },
        icon = { Icon(Icons.Outlined.VerifiedUser, null) },
        title = { Text(stringResource(Res.string.torrent_recheck_title)) },
        text = {
            Column {
                Text(stringResource(Res.string.torrent_recheck_text))
                Spacer(Modifier.height(8.dp))
                Text(item.fileName, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
        },
        confirmButton = { TextButton(onClick = vm::confirmRecheck) { Text(stringResource(Res.string.torrent_recheck_yes)) } },
        dismissButton = { TextButton(onClick = { vm.recheckConfirm.value = null }) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
fun ReleaseConfirmDialog(vm: MainViewModel) {
    val ask = vm.releaseConfirm.collectAsStateWithLifecycle().value ?: return
    val named = ask.app.isNotEmpty()
    AlertDialog(
        onDismissRequest = { vm.releaseConfirm.value = null },
        title = { Text(if (named) stringResource(Res.string.import_release_title, ask.app) else stringResource(Res.string.import_release_title_any)) },
        text = { Text(if (named) stringResource(Res.string.import_release_text, ask.app) else stringResource(Res.string.import_release_text_any)) },
        confirmButton = { TextButton(onClick = vm::confirmRelease) { Text(stringResource(Res.string.import_release_yes)) } },
        dismissButton = { TextButton(onClick = { vm.releaseConfirm.value = null }) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

enum class PermissionsReason { STARTUP, DELETE }

/** Permissions the platform wants but doesn't have; refreshed when the app comes back to the front. */
@Composable
fun rememberMissingPermissions(): List<PermissionInfo> {
    var tick by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle) { lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) { tick++ } }
    val platform = LocalPlatformUi.current
    val all = listOfNotNull(platform.notificationPermission(tick)) + platform.systemPermissions(tick)
    return all.filterNot { it.granted }
}

@Composable
fun PermissionsDialog(missing: List<PermissionInfo>, reason: PermissionsReason, onDismiss: () -> Unit) {
    if (missing.isEmpty()) {
        LaunchedEffect(Unit) { onDismiss() }
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.perm_prompt_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    stringResource(if (reason == PermissionsReason.DELETE) Res.string.perm_prompt_delete else Res.string.perm_prompt_text),
                    style = MaterialTheme.typography.bodyMedium,
                )
                missing.forEach { p ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f)) {
                            Text(stringResource(p.title), style = MaterialTheme.typography.titleSmall)
                            Text(stringResource(p.description), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        FilledTonalButton(onClick = p.request) { Text(stringResource(Res.string.perm_grant)) }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.perm_prompt_done)) } },
        dismissButton = if (reason == PermissionsReason.STARTUP) {
            { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.perm_prompt_later)) } }
        } else null,
    )
}
