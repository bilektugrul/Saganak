package dev.saganak.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.clickable
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.ui.draw.rotate
import java.time.ZoneId
import java.time.LocalDate
import java.time.Instant
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.data.LogCategory
import dev.saganak.data.LogEntry
import dev.saganak.data.LogFilter
import dev.saganak.data.LogLevel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** The general log (when [downloadId] is empty) or a single download's log. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LogScreen(vm: MainViewModel, downloadId: Long?, onBack: () -> Unit) {
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    val version by vm.logger.version.collectAsStateWithLifecycle()
    val all by vm.all.collectAsStateWithLifecycle()
    val settings by vm.prefs.settings.collectAsStateWithLifecycle()
    val item = downloadId?.let { id -> all.firstOrNull { it.id == id } }
    var minLevel by rememberSaveable { mutableStateOf(LogLevel.DEBUG) }
    var search by rememberSaveable { mutableStateOf("") }
    var searching by rememberSaveable { mutableStateOf(false) }
    var entries by remember { mutableStateOf<List<LogEntry>?>(null) }
    var menu by remember { mutableStateOf(false) }
    var confirmClear by remember { mutableStateOf(false) }
    val filter = LogFilter(downloadId = downloadId, minLevel = minLevel, search = search)
    fun closeSearch() {
        searching = false
        search = ""
    }
    val searchField = rememberBackTransition(searching, previous = if (searching) false else null, onBack = ::closeSearch)

    LaunchedEffect(version, minLevel, search, downloadId) {
        if (search.isNotEmpty()) delay(250)
        entries = vm.logger.query(filter)
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text(stringResource(Res.string.logs_title))
                        item?.let {
                            Text(it.fileName, style = MaterialTheme.typography.bodySmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                actions = {
                    IconButton(onClick = { if (searching) closeSearch() else searching = true }) {
                        Icon(Icons.Default.Search, stringResource(Res.string.logs_search))
                    }
                    IconButton(onClick = {
                        scope.launch {
                            platform.shareLog(vm.logger.export(filter, item?.fileName))
                        }
                    }) { Icon(Icons.Default.Share, stringResource(Res.string.logs_share)) }
                    Box {
                        IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, null) }
                        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(
                                text = { Text(stringResource(Res.string.logs_verbose)) },
                                trailingIcon = { Checkbox(checked = settings.verboseLog, onCheckedChange = null) },
                                onClick = { vm.updateSettings { it.copy(verboseLog = !it.verboseLog) } },
                            )
                            DropdownMenuItem(
                                text = { Text(stringResource(Res.string.logs_clear)) },
                                onClick = { menu = false; confirmClear = true },
                            )
                        }
                    }
                },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            searchField.AnimatedVisibility({ it }, enter = fadeIn() + expandVertically(), exit = fadeOut() + shrinkVertically()) {
                OutlinedTextField(
                    search, { search = it },
                    placeholder = { Text(stringResource(Res.string.logs_search)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                )
            }
            Row(
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                for (level in listOf(LogLevel.DEBUG, LogLevel.INFO, LogLevel.WARN, LogLevel.ERROR)) {
                    FilterChip(
                        selected = minLevel == level,
                        onClick = { minLevel = level },
                        label = { Text(stringResource(levelFilterLabel(level))) },
                        leadingIcon = if (level == LogLevel.DEBUG) null else ({ LevelDot(level) }),
                    )
                }
            }
            val list = entries
            when {
                list == null -> Unit
                list.isEmpty() -> Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(stringResource(Res.string.logs_empty), style = MaterialTheme.typography.titleMedium)
                        Spacer(Modifier.padding(4.dp))
                        Text(
                            stringResource(Res.string.logs_retention), style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                else -> {
                    val groups = remember(list) { list.groupBy { dayStart(it.time) } }
                    LazyColumn(contentPadding = PaddingValues(bottom = 24.dp)) {
                        groups.forEach { (day, rows) ->
                            item(key = "day-$day") { DayHeader(day) }
                            items(rows, key = { it.id }) { e ->
                                LogRow(e, showTitle = downloadId == null)
                                HorizontalDivider(
                                    Modifier.padding(start = 16.dp),
                                    color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.3f),
                                )
                            }
                        }
                        item(key = "footer") {
                            Text(
                                stringResource(Res.string.logs_retention),
                                Modifier.padding(16.dp),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text(stringResource(Res.string.logs_clear)) },
            text = { Text(stringResource(Res.string.logs_clear_confirm)) },
            confirmButton = {
                TextButton(onClick = { vm.logger.clear(downloadId); confirmClear = false }) { Text(stringResource(Res.string.logs_clear)) }
            },
            dismissButton = { TextButton(onClick = { confirmClear = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

/** The download's latest records on the detail page. */
@Composable
fun LogCard(vm: MainViewModel, downloadId: Long, onOpen: () -> Unit) {
    val version by vm.logger.version.collectAsStateWithLifecycle()
    var entries by remember { mutableStateOf(vm.shownLogs[downloadId].orEmpty()) }
    LaunchedEffect(version, downloadId) {
        entries = vm.logger.query(LogFilter(downloadId = downloadId, minLevel = LogLevel.INFO, limit = 5))
        vm.shownLogs[downloadId] = entries
    }
    if (entries.isEmpty()) return
    var open by rememberSaveable(downloadId) { mutableStateOf(false) }
    val turn by animateFloatAsState(if (open) 180f else 0f)
    Card(
        shape = MaterialTheme.shapes.large, colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
    ) {
        Column(Modifier.animateContentSize()) {
            Row(
                Modifier.fillMaxWidth().clickable { open = !open }.padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(stringResource(Res.string.logs_title), Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
                Icon(Icons.Default.ExpandMore, null, Modifier.rotate(turn), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (open) {
                entries.forEach { LogRow(it, showTitle = false, compact = true) }
                Text(
                    stringResource(Res.string.logs_show_all),
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.padding(start = 8.dp, end = 8.dp, bottom = 8.dp).clip(MaterialTheme.shapes.small)
                        .combinedClickable(onClick = onOpen).padding(8.dp),
                )
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LogRow(e: LogEntry, showTitle: Boolean, compact: Boolean = false) {
    val platform = LocalPlatformUi.current
    val haptics = LocalHapticFeedback.current
    var expanded by rememberSaveable(e.id) { mutableStateOf(false) }
    val colors = MaterialTheme.colorScheme
    val copyEntry = remember(e.id) {
        {
            platform.copy(buildString {
                append(TIME.format(Date(e.time))).append(' ').append(e.message)
                e.detail?.let { append('\n').append(it) }
            })
        }
    }
    Row(
        Modifier.fillMaxWidth()
            .onSecondaryClick(copyEntry)
            .combinedClickable(
                enabled = true,
                onClick = { if (e.detail != null) expanded = !expanded },
                onLongClick = {
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                    copyEntry()
                },
            )
            .padding(horizontal = 16.dp, vertical = if (compact) 6.dp else 10.dp)
            .animateContentSize(),
    ) {
        Box(Modifier.padding(top = 6.dp)) { LevelDot(e.level) }
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    TIME.format(Date(e.time)),
                    style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
                    color = colors.onSurfaceVariant,
                )
                Spacer(Modifier.width(8.dp))
                Text(
                    stringResource(categoryLabel(e.category)),
                    style = MaterialTheme.typography.labelSmall,
                    color = colors.onSurfaceVariant,
                    modifier = Modifier.clip(MaterialTheme.shapes.extraSmall).background(colors.surfaceContainerHighest)
                        .padding(horizontal = 6.dp, vertical = 1.dp),
                )
                if (e.repeat > 1) {
                    Spacer(Modifier.width(6.dp))
                    Text("×${e.repeat}", style = MaterialTheme.typography.labelSmall, color = colors.primary)
                }
            }
            val title = e.title
            if (showTitle && title != null) {
                Text(
                    title, style = MaterialTheme.typography.labelMedium, color = colors.onSurfaceVariant,
                    maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.padding(top = 2.dp),
                )
            }
            Text(
                e.message,
                style = MaterialTheme.typography.bodyMedium,
                color = if (e.level == LogLevel.ERROR) colors.error else colors.onSurface,
                modifier = Modifier.padding(top = 2.dp),
            )
            val detail = e.detail
            if (detail != null) {
                if (expanded) {
                    SelectionContainer {
                        Text(
                            detail,
                            style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                            color = colors.onSurfaceVariant,
                            modifier = Modifier.padding(top = 6.dp).fillMaxWidth().clip(MaterialTheme.shapes.small)
                                .background(colors.surfaceContainerHighest).padding(8.dp),
                        )
                    }
                } else {
                    Text(
                        detail.lineSequence().first(),
                        style = MaterialTheme.typography.bodySmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 2.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun DayHeader(day: Long) {
    val date = Instant.ofEpochMilli(day).atZone(ZoneId.systemDefault()).toLocalDate()
    val today = LocalDate.now()
    val text = when (date) {
        today -> stringResource(Res.string.logs_today)
        today.minusDays(1) -> stringResource(Res.string.logs_yesterday)
        else -> DateFormat.getDateInstance(DateFormat.MEDIUM).format(Date(day))
    }
    Text(
        text,
        Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surface).padding(horizontal = 16.dp, vertical = 8.dp),
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
private fun LevelDot(level: LogLevel) {
    Box(Modifier.size(8.dp).clip(CircleShape).background(levelColor(level)))
}

@Composable
private fun levelColor(level: LogLevel): Color = when (level) {
    LogLevel.DEBUG -> MaterialTheme.colorScheme.outline
    LogLevel.INFO -> MaterialTheme.colorScheme.primary
    LogLevel.WARN -> if (MaterialTheme.colorScheme.background.luminance() < 0.5f) Color(0xFFFFB74D) else Color(0xFFB26A00)
    LogLevel.ERROR -> MaterialTheme.colorScheme.error
}

private fun levelFilterLabel(level: LogLevel) = when (level) {
    LogLevel.DEBUG -> Res.string.logs_level_all
    LogLevel.INFO -> Res.string.logs_level_info
    LogLevel.WARN -> Res.string.logs_level_warn
    LogLevel.ERROR -> Res.string.logs_level_error
}

private fun categoryLabel(c: LogCategory) = when (c) {
    LogCategory.QUEUE -> Res.string.log_cat_queue
    LogCategory.PROBE -> Res.string.log_cat_probe
    LogCategory.CONNECTION -> Res.string.log_cat_connection
    LogCategory.HTTP -> Res.string.log_cat_http
    LogCategory.NETWORK -> Res.string.log_cat_network
    LogCategory.STORAGE -> Res.string.log_cat_storage
    LogCategory.SYSTEM -> Res.string.log_cat_system
    LogCategory.TORRENT -> Res.string.log_cat_torrent
}

private fun dayStart(time: Long): Long = java.util.Calendar.getInstance().apply {
    timeInMillis = time
    set(java.util.Calendar.HOUR_OF_DAY, 0)
    set(java.util.Calendar.MINUTE, 0)
    set(java.util.Calendar.SECOND, 0)
    set(java.util.Calendar.MILLISECOND, 0)
}.timeInMillis

private val TIME = SimpleDateFormat("HH:mm:ss", Locale.getDefault())
