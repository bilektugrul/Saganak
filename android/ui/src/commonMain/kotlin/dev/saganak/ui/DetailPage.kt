package dev.saganak.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Share
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryScrollableTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import dev.saganak.core.DownloadController
import dev.saganak.engine.SegmentState
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/** A filled stretch of a progress bar, [from] and [to] between 0 and 1; [share] of it is there. */
data class Fill(val from: Float, val to: Float, val share: Float = 1f)

/** What the connections have of a file of [total] bytes, each from where it began. */
fun segmentFills(segments: List<SegmentState>, total: Long): List<Fill> {
    if (total <= 0) return emptyList()
    return segments.mapNotNull { s ->
        val from = (s.start.toFloat() / total).coerceIn(0f, 1f)
        val to = (s.position.toFloat() / total).coerceIn(0f, 1f)
        Fill(from, to).takeIf { to > from }
    }
}

fun fillTo(fraction: Float): List<Fill> = if (fraction > 0f) listOf(Fill(0f, fraction.coerceAtMost(1f))) else emptyList()

/** How far something is, for the card on the first tab and the strip on the others. */
internal class Progress(
    /** In large letters: the percentage, or the bytes while the size isn't known. */
    val amount: String,
    val size: String,
    val fraction: Float,
    val fills: List<Fill>,
    val figures: List<Pair<String, String>>,
    val speed: String? = null,
    val history: List<Long>? = null,
    val note: String? = null,
    val failed: Boolean = false,
)

/** The details of one thing in tabs that are swiped or picked; every tab but the first has its progress on top. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DetailPage(
    tabs: List<DetailTab>, pager: PagerState, name: String, topBar: @Composable () -> Unit, progress: @Composable () -> Progress,
    page: @Composable (tab: DetailTab, side: Dp) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val current = pager.currentPage.coerceAtMost(tabs.lastIndex)
    Scaffold(topBar = topBar) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            PrimaryScrollableTabRow(current, edgePadding = 8.dp) {
                tabs.forEachIndexed { i, tab ->
                    Tab(
                        current == i, { scope.launch { pager.animateScrollToPage(i) } },
                        text = { Text(stringResource(tab.title), maxLines = 1) },
                    )
                }
            }
            BoxWithConstraints(Modifier.weight(1f)) {
                val side = ((maxWidth - 840.dp) / 2).coerceAtLeast(0.dp) + 16.dp
                HorizontalPager(pager, Modifier.fillMaxSize(), key = { tabs.getOrElse(it) { DetailTab.STATUS } }) { index ->
                    val tab = tabs.getOrElse(index) { DetailTab.STATUS }
                    if (tab == DetailTab.STATUS) page(tab, side)
                    else Column(Modifier.fillMaxSize()) {
                        Strip(name, progress(), Modifier.padding(start = side, end = side, top = 16.dp, bottom = 14.dp))
                        Box(Modifier.weight(1f)) { page(tab, side) }
                    }
                }
            }
        }
    }
}

@Composable
private fun Strip(name: String, progress: Progress, modifier: Modifier) = Column(modifier, Arrangement.spacedBy(7.dp)) {
    val style = MaterialTheme.typography.bodySmall
    val color = MaterialTheme.colorScheme.onSurfaceVariant
    Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(name, Modifier.weight(1f), style = style, color = color, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(listOfNotNull(progress.amount, progress.speed).joinToString(" · "), style = style, color = color, maxLines = 1)
    }
    ProgressBar(fillTo(progress.fraction), progress.fraction, 6.dp, progress.failed)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DetailTopBar(
    onBack: () -> Unit, onShare: (() -> Unit)?, onDelete: (() -> Unit)?, menu: List<DetailAction>,
    shareLabel: StringResource = Res.string.action_share, deleteLabel: StringResource = Res.string.action_delete, onAction: (DetailAction) -> Unit,
) {
    var open by remember { mutableStateOf(false) }

    @Composable
    fun button(text: StringResource, icon: ImageVector, action: () -> Unit) =
        IconButton(onClick = action) { Icon(icon, stringResource(text)) }

    TopAppBar(
        title = { Text(stringResource(Res.string.detail_title), maxLines = 1, overflow = TextOverflow.Ellipsis) },
        navigationIcon = { button(Res.string.action_back, Icons.AutoMirrored.Filled.ArrowBack, onBack) },
        actions = {
            if (onShare != null) button(shareLabel, Icons.Default.Share, onShare)
            if (onDelete != null) button(deleteLabel, Icons.Default.Delete, onDelete)
            if (menu.isNotEmpty()) Box {
                button(Res.string.action_more, Icons.Default.MoreVert) { open = true }
                DropdownMenu(open, onDismissRequest = { open = false }) {
                    menu.forEach { action ->
                        DropdownMenuItem(
                            text = { Text(stringResource(action.title), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            leadingIcon = { Icon(action.icon, null) },
                            onClick = { open = false; onAction(action) },
                        )
                    }
                }
            }
        },
    )
}

/** The content of the first tab. */
@Composable
internal fun StatusColumn(side: Dp, content: @Composable ColumnScope.() -> Unit) = Column(
    Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(start = side, end = side, top = 16.dp, bottom = 24.dp),
    verticalArrangement = Arrangement.spacedBy(14.dp), content = content,
)

/** The content of another tab that is scrolled as a whole. */
@Composable
internal fun TabColumn(side: Dp, content: @Composable ColumnScope.() -> Unit) = Column(
    Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(start = side, end = side, bottom = 24.dp),
    verticalArrangement = Arrangement.spacedBy(14.dp), content = content,
)

@Composable
internal fun DetailHead(icon: ImageVector, name: String, state: String, failed: Boolean) =
    Row(horizontalArrangement = Arrangement.spacedBy(14.dp), verticalAlignment = Alignment.CenterVertically) {
        val colors = MaterialTheme.colorScheme
        Surface(shape = MaterialTheme.shapes.medium, color = colors.primaryContainer, contentColor = colors.onPrimaryContainer, modifier = Modifier.size(48.dp)) {
            Box(contentAlignment = Alignment.Center) { Icon(icon, null) }
        }
        Column(Modifier.weight(1f)) {
            SelectionContainer { Text(name, style = MaterialTheme.typography.titleMedium) }
            Text(state, style = MaterialTheme.typography.bodyMedium, color = if (failed) colors.error else colors.onSurfaceVariant)
        }
    }

@Composable
internal fun DetailCard(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) = Card(
    modifier.fillMaxWidth(), shape = MaterialTheme.shapes.large,
    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
) { Column(Modifier.padding(16.dp), content = content) }

/** A card's title with a few words about it at the other end, and [button] after them. */
@Composable
internal fun CardTitle(text: String, about: String? = null, button: (@Composable () -> Unit)? = null) =
    Row(Modifier.fillMaxWidth().heightIn(min = if (button == null) 24.dp else 48.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(text, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall)
        if (about != null) Text(
            about, Modifier.padding(start = 8.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        button?.invoke()
    }

/** Something the user should know, in the error colour when it went wrong. */
@Composable
internal fun NoticeCard(title: String, text: String?, failed: Boolean = true, content: @Composable ColumnScope.() -> Unit = {}) {
    val colors = MaterialTheme.colorScheme
    Card(
        Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.large,
        colors = if (failed) CardDefaults.cardColors(colors.errorContainer, colors.onErrorContainer)
        else CardDefaults.cardColors(colors.secondaryContainer, colors.onSecondaryContainer),
    ) {
        Column(Modifier.padding(horizontal = 16.dp, vertical = 14.dp), Arrangement.spacedBy(4.dp)) {
            Text(title, style = MaterialTheme.typography.titleSmall)
            text?.let { Text(it, style = MaterialTheme.typography.bodyMedium) }
            content()
        }
    }
}

/** A list as long as its card, under the card's title. */
@Composable
internal fun PageList(title: String, about: String?, side: Dp, content: LazyListScope.() -> Unit) =
    DetailCard(Modifier.padding(start = side, end = side, bottom = 16.dp)) {
        CardTitle(title, about)
        LazyColumn(content = content)
    }

@Composable
internal fun Loading() = Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }

/** The colour of pieces and parts that aren't here, which has to be seen next to those that are. */
@Composable
internal fun missingColor(): Color = lerp(MaterialTheme.colorScheme.surface, MaterialTheme.colorScheme.outline, 0.65f)

/** The one kind of bar every page has. */
@Composable
internal fun ProgressBar(fills: List<Fill>, fraction: Float, height: Dp, failed: Boolean = false) {
    val colors = MaterialTheme.colorScheme
    val full = if (failed) colors.error else colors.primary
    val empty = colors.surfaceContainerHighest
    val mirrored = LocalLayoutDirection.current == LayoutDirection.Rtl
    Canvas(
        Modifier.fillMaxWidth().height(height).clip(CircleShape).background(empty)
            .semantics { progressBarRangeInfo = ProgressBarRangeInfo(fraction.coerceIn(0f, 1f), 0f..1f) },
    ) {
        fills.forEach { fill ->
            val from = if (mirrored) 1f - fill.to else fill.from
            // A little wider, so no line shows between two that touch.
            if (fill.share > 0f) drawRect(
                lerp(empty, full, fill.share), Offset(from * size.width, 0f), Size((fill.to - fill.from) * size.width + 0.5f, size.height),
            )
        }
    }
}

/** How many columns [most] of them can have where each needs [least] with the normal size of text. */
@Composable
private fun columnsIn(width: Dp, most: Int, least: Dp): Int {
    val fits = (width / (least * LocalDensity.current.fontScale.coerceAtLeast(1f))).toInt()
    return if (fits >= most) most else 2
}

@Composable
internal fun ProgressCard(progress: Progress) = DetailCard {
    val colors = MaterialTheme.colorScheme
    Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(
            progress.amount, style = MaterialTheme.typography.displaySmall, color = if (progress.failed) colors.error else colors.primary,
        )
        Text(progress.size, Modifier.weight(1f).padding(bottom = 4.dp), style = MaterialTheme.typography.bodyMedium, textAlign = TextAlign.End)
    }
    Spacer(Modifier.height(12.dp))
    ProgressBar(progress.fills, progress.fraction, 12.dp, progress.failed)
    progress.note?.let { Text(it, Modifier.padding(top = 8.dp), style = MaterialTheme.typography.bodyMedium) }
    if (progress.figures.isNotEmpty()) BoxWithConstraints(Modifier.padding(top = 14.dp)) {
        val columns = columnsIn(maxWidth, progress.figures.size, 68.dp)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            progress.figures.chunked(columns).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    row.forEach { (label, value) -> Stat(label, value, Modifier.weight(1f).semantics(mergeDescendants = true) {}) }
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
    progress.history?.let { SpeedGraph(it, Modifier.fillMaxWidth().padding(top = 10.dp).height(64.dp)) }
}

/** The page's most useful actions in one row, or in two with large text. */
@Composable
internal fun ActionTiles(actions: List<DetailAction>, enabled: (DetailAction) -> Boolean = { true }, onAction: (DetailAction) -> Unit) {
    if (actions.isEmpty()) return
    BoxWithConstraints {
        val columns = columnsIn(maxWidth, actions.size, 72.dp)
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            actions.chunked(columns).forEachIndexed { at, row ->
                Row(Modifier.height(IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    row.forEachIndexed { i, action ->
                        val main = at == 0 && i == 0 && action != DetailAction.STOP_SENDING
                        ActionTile(action, main, enabled(action), Modifier.weight(1f).fillMaxHeight()) { onAction(action) }
                    }
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
private fun ActionTile(action: DetailAction, main: Boolean, enabled: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    val content = if (main) colors.onPrimary else colors.onSurface
    Surface(
        onClick, modifier.heightIn(min = 68.dp).semantics { role = Role.Button }, enabled = enabled, shape = MaterialTheme.shapes.large,
        color = if (main) colors.primary else colors.surfaceContainerHighest, contentColor = if (enabled) content else content.copy(alpha = 0.38f),
    ) {
        Column(
            Modifier.padding(start = 4.dp, end = 4.dp, top = 11.dp, bottom = 9.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp), horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Icon(action.icon, null)
            Text(
                stringResource(action.title), style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center,
                fontWeight = if (main) FontWeight.SemiBold else null,
            )
        }
    }
}

/** A row about a part, a file or a server: its name and [value], a bar up to [fraction], then two smaller texts. Below 0 the bar only moves. */
@Composable
internal fun PartRow(
    title: String, value: String, modifier: Modifier = Modifier, fraction: Float? = null, left: String? = null, right: String? = null,
    valueColor: Color = MaterialTheme.colorScheme.onSurface, leftColor: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    titleLines: Int = 1, about: String? = null,
) = Column(modifier.fillMaxWidth().padding(vertical = 10.dp), Arrangement.spacedBy(5.dp)) {
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium, maxLines = titleLines, overflow = TextOverflow.Ellipsis)
        if (value.isNotEmpty()) Text(value, style = MaterialTheme.typography.bodyMedium, color = valueColor)
    }
    if (!about.isNullOrEmpty()) Text(
        about, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        maxLines = 1, overflow = TextOverflow.StartEllipsis,
    )
    if (fraction != null) {
        if (fraction >= 0f) ProgressBar(fillTo(fraction), fraction, 6.dp)
        else LinearProgressIndicator(Modifier.fillMaxWidth().height(6.dp), trackColor = MaterialTheme.colorScheme.surfaceContainerHighest)
    }
    if (!left.isNullOrEmpty() || !right.isNullOrEmpty()) Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(left.orEmpty(), Modifier.weight(1f), style = MaterialTheme.typography.bodySmall, color = leftColor)
        if (!right.isNullOrEmpty()) Text(right, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
internal fun RowDivider() = HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f))

@Composable
internal fun timeText(ms: Long): String = if (ms >= 1000) durationText(ms / 1000) else "—"

private const val SAMPLE_MS = 500L

/** The speeds seen since the page opened, for what the core keeps none of; nothing is added unless it [runs]. */
@Composable
internal fun rememberSpeeds(runs: Boolean, speed: () -> Long): List<Long> {
    val seen = remember { mutableStateListOf<Long>() }
    val now by rememberUpdatedState(speed)
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(runs, lifecycle) {
        if (!runs) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            while (true) {
                seen.add(now())
                if (seen.size > DownloadController.HISTORY) seen.removeAt(0)
                delay(SAMPLE_MS)
            }
        }
    }
    return seen
}
