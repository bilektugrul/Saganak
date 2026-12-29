package dev.saganak.ui

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.Icons
import androidx.compose.material3.IconButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.Scaffold
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.core.StatsBucket
import dev.saganak.core.StatsPeriod
import dev.saganak.core.StatsReport
import dev.saganak.core.FileRow
import dev.saganak.engine.FileCategory
import dev.saganak.engine.Format
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.time.temporal.ChronoUnit
import java.util.Locale
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.material3.FilterChip
import androidx.compose.material.icons.outlined.CalendarMonth
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.DateRangePicker
import androidx.compose.material3.DateRangePickerDefaults
import androidx.compose.material3.DatePickerDefaults
import androidx.compose.material3.DatePickerDialog
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.SelectableDates
import androidx.compose.material3.rememberDateRangePickerState
import java.time.LocalDate
import java.time.ZoneOffset

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StatsScreen(vm: MainViewModel, onBack: () -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(Res.string.settings_stats)) },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
            )
        },
    ) { padding ->
        Column(
            Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            StatsSection(vm)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
private fun StatsSection(vm: MainViewModel) {
    var period by rememberSaveable { mutableStateOf(StatsPeriod.WEEK) }
    var fromDay by rememberSaveable { mutableStateOf<Long?>(null) }
    var toDay by rememberSaveable { mutableStateOf<Long?>(null) }
    val from = fromDay?.let { LocalDate.ofEpochDay(it) }
    val to = toDay?.let { LocalDate.ofEpochDay(it) }
    var pickDates by remember { mutableStateOf(false) }
    val version by vm.statsVersion.collectAsStateWithLifecycle()
    var report by remember { mutableStateOf<StatsReport?>(null) }
    var confirmClear by remember { mutableStateOf(false) }
    LaunchedEffect(period, from, to, version) { report = vm.stats(period, from, to) }
    val picked = if (period == StatsPeriod.DAYS && from != null && to != null) spanLabel(from, to) else null

    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        StatsPeriod.entries.filter { it != StatsPeriod.DAYS }.forEach { p ->
            FilterChip(period == p, { period = p }, { Text(periodLabel(p), maxLines = 1) })
        }
        FilterChip(
            selected = period == StatsPeriod.DAYS,
            onClick = { pickDates = true },
            label = { Text(picked ?: stringResource(Res.string.period_pick_dates), maxLines = 1) },
            leadingIcon = { Icon(Icons.Outlined.CalendarMonth, null, Modifier.size(18.dp)) },
        )
    }
    if (pickDates) {
        DatesDialog(from, to, onDismiss = { pickDates = false }) { first, last ->
            fromDay = first.toEpochDay()
            toDay = last.toEpochDay()
            period = StatsPeriod.DAYS
            pickDates = false
        }
    }

    val settings by vm.settings.collectAsStateWithLifecycle()
    if (!settings.statsRecord) {
        Text(stringResource(Res.string.stats_off), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }

    val r = report
    if (r == null || r.period != period || r.from != from || r.to != to) {
        Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        return
    }

    // Title count
    Column {
        Text(Format.bytes(r.bytes), style = MaterialTheme.typography.displaySmall, color = MaterialTheme.colorScheme.primary)
        Text(stringResource(Res.string.stats_downloaded_in, picked ?: periodLabel(period).lowercase()), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }

    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Tile(stringResource(Res.string.stats_completed), r.completed.toString(), Modifier.weight(1f))
        Tile(stringResource(Res.string.stats_failed), r.failed.toString(), Modifier.weight(1f))
    }
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Tile(stringResource(Res.string.stats_avg_speed), if (r.averageSpeed > 0) speedText(r.averageSpeed) else "—", Modifier.weight(1f))
        Tile(stringResource(Res.string.stats_peak_speed), if (r.peakSpeed > 0) speedText(r.peakSpeed) else "—", Modifier.weight(1f))
    }
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Tile(stringResource(Res.string.stats_active_time), if (r.activeMs > 0) durationText(r.activeMs / 1000) else "—", Modifier.weight(1f))
        Tile(
            stringResource(Res.string.stats_busiest_day),
            r.busiestDay?.let { (day, bytes) -> day.format(DateTimeFormatter.ofPattern("d MMM", locale())) + " · " + Format.bytes(bytes) } ?: "—",
            Modifier.weight(1f),
        )
    }

    if (r.uploaded > 0) {
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Tile(stringResource(Res.string.stats_uploaded), Format.bytes(r.uploaded), Modifier.weight(1f))
            Tile(
                stringResource(Res.string.stats_ratio),
                ratioText(r.ratioPercent),
                Modifier.weight(1f),
            )
        }
    }

    StatsCard(stringResource(Res.string.stats_over_time)) {
        var showUploads by rememberSaveable { mutableStateOf(false) }
        val uploads = showUploads && r.uploaded > 0
        if (r.uploaded > 0) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(!uploads, { showUploads = false }, { Text(stringResource(Res.string.stats_downloaded)) })
                FilterChip(uploads, { showUploads = true }, { Text(stringResource(Res.string.stats_uploaded)) })
            }
        }
        BytesBarChart(r.buckets, r.unit, period) { if (uploads) it.uploaded else it.bytes }
    }

    StatsCard(stringResource(Res.string.stats_top_domains)) {
        if (r.domains.isEmpty()) Empty()
        val max = r.domains.maxOfOrNull { it.bytes }?.coerceAtLeast(1) ?: 1
        r.domains.forEach { d ->
            RankRow(
                title = domainName(d.domain),
                value = Format.bytes(d.bytes),
                subtitle = pluralStringResource(Res.plurals.stats_files, d.files, d.files),
                fraction = d.bytes.toFloat() / max,
            )
        }
    }

    StatsCard(stringResource(Res.string.stats_categories)) {
        if (r.categories.isEmpty()) Empty()
        val max = r.categories.maxOfOrNull { it.bytes }?.coerceAtLeast(1) ?: 1
        r.categories.forEach { c ->
            val cat = FileCategory.entries.firstOrNull { it.name == c.category } ?: FileCategory.OTHER
            RankRow(
                title = categoryLabel(cat),
                value = Format.bytes(c.bytes),
                subtitle = pluralStringResource(Res.plurals.stats_files, c.files, c.files),
                fraction = c.bytes.toFloat() / max,
                icon = { Icon(categoryIcon(cat), null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant) },
            )
        }
    }

    var removing by remember { mutableStateOf<FileRow?>(null) }
    StatsCard(stringResource(Res.string.stats_records)) {
        RecordRow(stringResource(Res.string.stats_largest), r.largest, { removing = it }) { Format.bytes(it.size) }
        RecordRow(stringResource(Res.string.stats_fastest), r.fastest, { removing = it }) { speedText(it.size * 1000 / it.activeMs) }
    }

    removing?.let { file ->
        AlertDialog(
            onDismissRequest = { removing = null },
            text = { Text(stringResource(Res.string.stats_remove_confirm, file.name)) },
            confirmButton = { TextButton(onClick = { vm.deleteStatsFile(file.id); removing = null }) { Text(stringResource(Res.string.stats_remove)) } },
            dismissButton = { TextButton(onClick = { removing = null }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }

    StatsCard(stringResource(Res.string.stats_all_time)) {
        ValueRow(stringResource(Res.string.stats_total_downloaded), Format.bytes(r.allTimeBytes))
        if (r.allTimeUploaded > 0) {
            ValueRow(stringResource(Res.string.stats_total_uploaded), Format.bytes(r.allTimeUploaded))
            ValueRow(stringResource(Res.string.stats_ratio), ratioText(r.allTimeRatioPercent))
        }
        ValueRow(stringResource(Res.string.stats_total_files), r.allTimeFiles.toString())
        ValueRow(
            stringResource(Res.string.stats_since),
            r.firstRecord?.let { DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale()).format(Instant.ofEpochMilli(it).atZone(ZoneId.systemDefault())) } ?: "—",
        )
    }

    TextButton(onClick = { confirmClear = true }, modifier = Modifier.padding(bottom = 16.dp)) {
        Text(stringResource(Res.string.stats_clear), color = MaterialTheme.colorScheme.error)
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            text = { Text(stringResource(Res.string.stats_clear_confirm)) },
            confirmButton = { TextButton(onClick = { vm.clearStats(); confirmClear = false }) { Text(stringResource(Res.string.stats_clear)) } },
            dismissButton = { TextButton(onClick = { confirmClear = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}

/** Picks a day, or the first and last day of a range; days still to come can't be picked. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun DatesDialog(from: LocalDate?, to: LocalDate?, onDismiss: () -> Unit, onPicked: (LocalDate, LocalDate) -> Unit) {
    val today = LocalDate.now()
    val state = rememberDateRangePickerState(
        initialSelectedStartDateMillis = from?.toUtcMillis(),
        initialSelectedEndDateMillis = to?.toUtcMillis(),
        initialDisplayedMonthMillis = (to ?: today).toUtcMillis(),
        selectableDates = object : SelectableDates {
            override fun isSelectableDate(utcTimeMillis: Long) = !utcDate(utcTimeMillis).isAfter(today)
            override fun isSelectableYear(year: Int) = year <= today.year
        },
    )
    val formatter = remember { DatePickerDefaults.dateFormatter() }
    DatePickerDialog(
        onDismissRequest = onDismiss,
        confirmButton = {
            TextButton(
                enabled = state.selectedStartDateMillis != null,
                onClick = {
                    state.selectedStartDateMillis?.let { start ->
                        onPicked(utcDate(start), utcDate(state.selectedEndDateMillis ?: start))
                    }
                },
            ) { Text(stringResource(Res.string.action_ok)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    ) {
        DateRangePicker(
            state,
            Modifier.weight(1f),
            dateFormatter = formatter,
            title = { Text(stringResource(Res.string.period_pick_dates), Modifier.padding(start = 24.dp, end = 12.dp, top = 16.dp)) },
            // The default headline is too wide for two dates on one line of a phone.
            headline = {
                ProvideTextStyle(MaterialTheme.typography.titleMedium) {
                    DateRangePickerDefaults.DateRangePickerHeadline(
                        selectedStartDateMillis = state.selectedStartDateMillis,
                        selectedEndDateMillis = state.selectedEndDateMillis,
                        displayMode = state.displayMode,
                        dateFormatter = formatter,
                        modifier = Modifier.padding(start = 24.dp, bottom = 12.dp),
                    )
                }
            },
        )
    }
}

private fun LocalDate.toUtcMillis() = atStartOfDay(ZoneOffset.UTC).toInstant().toEpochMilli()

private fun utcDate(millis: Long): LocalDate = Instant.ofEpochMilli(millis).atZone(ZoneOffset.UTC).toLocalDate()

@Composable
private fun dayLabel(day: LocalDate): String = day.format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale()))

@Composable
private fun ratioText(percent: Long): String = if (percent > 0) String.format(locale(), "%.2f", percent / 100.0) else "—"

@Composable
private fun spanLabel(from: LocalDate, to: LocalDate): String = if (from == to) dayLabel(from) else "${dayLabel(from)} – ${dayLabel(to)}"

@Composable
private fun locale(): Locale = Locale.forLanguageTag(androidx.compose.ui.text.intl.Locale.current.toLanguageTag())

@Composable
private fun periodLabel(p: StatsPeriod) = stringResource(
    when (p) {
        StatsPeriod.TODAY -> Res.string.period_today
        StatsPeriod.YESTERDAY -> Res.string.period_yesterday
        StatsPeriod.DAYS -> Res.string.period_pick_dates
        StatsPeriod.WEEK -> Res.string.period_week
        StatsPeriod.MONTH -> Res.string.period_month
        StatsPeriod.YEAR -> Res.string.period_year
        StatsPeriod.ALL -> Res.string.period_all
    }
)

@Composable
private fun StatsCard(title: String, content: @Composable () -> Unit) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(title, style = MaterialTheme.typography.titleSmall)
            content()
        }
    }
}

@Composable
private fun Tile(label: String, value: String, modifier: Modifier) {
    Card(modifier, colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp)) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(value, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun Empty() {
    Text(stringResource(Res.string.stats_empty), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun RankRow(title: String, value: String, subtitle: String, fraction: Float, icon: (@Composable () -> Unit)? = null) {
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (icon != null) {
                icon()
                Spacer(Modifier.width(8.dp))
            }
            Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(value, style = MaterialTheme.typography.labelLarge)
        }
        Spacer(Modifier.height(4.dp))
        Box(Modifier.fillMaxWidth().height(6.dp).clip(MaterialTheme.shapes.extraSmall).background(MaterialTheme.colorScheme.surfaceContainerHighest)) {
            Box(
                Modifier.fillMaxWidth(fraction.coerceIn(0.01f, 1f)).height(6.dp)
                    .clip(MaterialTheme.shapes.extraSmall).background(MaterialTheme.colorScheme.primary)
            )
        }
        Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun RecordRow(label: String, row: FileRow?, onRemove: (FileRow) -> Unit, value: @Composable (FileRow) -> String) {
    Column {
        Text(label, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        if (row == null) {
            Text("—", style = MaterialTheme.typography.bodyMedium)
        } else {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(row.name, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.width(8.dp))
                Text(value(row), style = MaterialTheme.typography.labelLarge)
                IconButton(onClick = { onRemove(row) }) {
                    Icon(Icons.Outlined.Delete, stringResource(Res.string.stats_remove_from), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
            Text(domainName(row.domain), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** The files paired devices sent are counted together. */
@Composable
private fun domainName(domain: String): String = if (domain == "devices") stringResource(Res.string.stats_devices) else domain

@Composable
private fun ValueRow(label: String, value: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(label, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        Text(value, style = MaterialTheme.typography.labelLarge)
    }
}

/** Bytes over time, given by [value]: a single series of round-topped bars sitting on the baseline; tap for details. */
@Composable
private fun BytesBarChart(buckets: List<StatsBucket>, unit: ChronoUnit, period: StatsPeriod, value: (StatsBucket) -> Long) {
    val loc = locale()
    val zone = ZoneId.systemDefault()
    val shortFmt = DateTimeFormatter.ofPattern(
        when (unit) {
            ChronoUnit.HOURS -> "HH"
            ChronoUnit.DAYS -> when (period) {
                StatsPeriod.WEEK -> "EEE"
                StatsPeriod.DAYS -> "d MMM"
                else -> "d"
            }
            ChronoUnit.MONTHS -> "MMM"
            else -> "yyyy"
        },
        loc,
    )
    val longFmt = DateTimeFormatter.ofPattern(
        when (unit) {
            ChronoUnit.HOURS -> "HH:00"
            ChronoUnit.DAYS -> "d MMMM, EEEE"
            ChronoUnit.MONTHS -> "MMMM yyyy"
            else -> "yyyy"
        },
        loc,
    )
    fun fmt(f: DateTimeFormatter, ms: Long) = f.format(Instant.ofEpochMilli(ms).atZone(zone))

    var selected by remember(buckets.firstOrNull()?.start, buckets.size) { mutableIntStateOf(-1) }
    val max = buckets.maxOfOrNull(value)?.coerceAtLeast(1) ?: 1
    val colors = MaterialTheme.colorScheme

    Text(
        if (selected in buckets.indices) "${fmt(longFmt, buckets[selected].start)} · ${Format.bytes(value(buckets[selected]))}"
        else stringResource(Res.string.stats_chart_hint, Format.bytes(buckets.maxOfOrNull(value) ?: 0)),
        style = MaterialTheme.typography.bodySmall,
        color = colors.onSurfaceVariant,
    )
    Canvas(
        Modifier.fillMaxWidth().height(140.dp).pointerInput(buckets.size) {
            detectTapGestures { pos ->
                if (buckets.isEmpty()) return@detectTapGestures
                val index = (pos.x / (size.width.toFloat() / buckets.size)).toInt().coerceIn(0, buckets.lastIndex)
                selected = if (selected == index) -1 else index
            }
        },
    ) {
        if (buckets.isEmpty()) return@Canvas
        val slot = size.width / buckets.size
        val gap = 2.dp.toPx()
        val barW = (slot - gap).coerceAtLeast(1f)
        val radius = minOf(4.dp.toPx(), barW / 2)
        buckets.forEachIndexed { i, b ->
            if (value(b) <= 0) return@forEachIndexed
            val h = (value(b).toFloat() / max * size.height).coerceAtLeast(2.dp.toPx())
            val left = i * slot + gap / 2
            val path = Path().apply {
                addRoundRect(
                    RoundRect(
                        left = left, top = size.height - h, right = left + barW, bottom = size.height,
                        topLeftCornerRadius = CornerRadius(radius), topRightCornerRadius = CornerRadius(radius),
                        bottomRightCornerRadius = CornerRadius.Zero, bottomLeftCornerRadius = CornerRadius.Zero,
                    )
                )
            }
            val alpha = if (selected < 0 || selected == i) 1f else 0.35f
            drawPath(path, colors.primary.copy(alpha = alpha))
        }
        drawLine(colors.outlineVariant, Offset(0f, size.height), Offset(size.width, size.height), strokeWidth = 1.dp.toPx())
    }
    // Axis labels: at most ~6 so it doesn't get crowded
    val step = ((buckets.size + 5) / 6).coerceAtLeast(1)
    Row(Modifier.fillMaxWidth()) {
        buckets.forEachIndexed { i, b ->
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                if (i % step == 0) {
                    Text(
                        fmt(shortFmt, b.start),
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.onSurfaceVariant,
                        maxLines = 1,
                        softWrap = false,
                        modifier = Modifier.wrapContentWidth(unbounded = true),
                    )
                }
            }
        }
    }
}
