package dev.saganak.ui

import androidx.compose.foundation.layout.Box
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Sort
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.delay
import org.jetbrains.compose.resources.stringResource

enum class PartSort { NUMBER, DOWNLOADED, PROGRESS, SPEED }

/** What a connection is sorted by; null where it has no such figure now. */
class PartFigures(val index: Int, val downloaded: Long?, val progress: Double?, val speed: Long?) {
    fun of(by: PartSort): Double? = when (by) {
        PartSort.NUMBER -> index.toDouble()
        PartSort.DOWNLOADED -> downloaded?.toDouble()
        PartSort.PROGRESS -> progress
        PartSort.SPEED -> speed?.toDouble()
    }
}

/** Figures start with the largest, numbers with the smallest. A row without the figure comes last either way. */
fun <T> sortParts(rows: List<T>, by: PartSort, reversed: Boolean, figures: (T) -> PartFigures): List<T> {
    val largestFirst = (by != PartSort.NUMBER) != reversed
    return rows.map { it to figures(it) }.sortedWith(
        compareBy<Pair<T, PartFigures>> { it.second.of(by) == null }
            .thenBy { (_, f) -> (f.of(by) ?: 0.0).let { if (largestFirst) -it else it } }
            .thenBy { it.second.index },
    ).map { it.first }
}

private class ShownOrder {
    var at = 0L
    var places: Map<Int, Int> = emptyMap()
}

private const val RESORT_MS = 2_000L

/** The rows sorted; by a figure that changes all the time they move only every so often, so they can be read. */
@Composable
internal fun <T> rememberSortedParts(rows: List<T>, by: PartSort, reversed: Boolean, figures: (T) -> PartFigures): List<T> {
    val shown = remember(by, reversed) { ShownOrder() }
    var quiet by remember { mutableIntStateOf(0) }
    // Sorts once more when nothing new comes, as after a pause.
    LaunchedEffect(rows, by, reversed) {
        if (by != PartSort.NUMBER) { delay(RESORT_MS + 50); quiet++ }
    }
    val now = remember(rows, quiet) { System.currentTimeMillis() }
    val holds = by != PartSort.NUMBER && now - shown.at in 0 until RESORT_MS && rows.all { figures(it).index in shown.places }
    val sorted = if (holds) rows.sortedBy { shown.places.getValue(figures(it).index) } else sortParts(rows, by, reversed, figures)
    if (!holds) shown.at = now
    shown.places = sorted.withIndex().associate { (place, row) -> figures(row).index to place }
    return sorted
}

@Composable
internal fun PartSortButton(by: PartSort, reversed: Boolean, onPick: (PartSort, Boolean) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.AutoMirrored.Filled.Sort, stringResource(Res.string.action_sort)) }
        DropdownMenu(open, onDismissRequest = { open = false }) {
            PartSort.entries.forEach { sort ->
                DropdownMenuItem(
                    text = { Text(partSortLabel(sort)) },
                    leadingIcon = { RadioButton(selected = by == sort, onClick = null) },
                    onClick = { onPick(sort, false); open = false },
                )
            }
            HorizontalDivider()
            DropdownMenuItem(
                text = { Text(stringResource(Res.string.sort_reversed)) },
                leadingIcon = { Checkbox(checked = reversed, onCheckedChange = null) },
                onClick = { onPick(by, !reversed); open = false },
            )
        }
    }
}

@Composable
private fun partSortLabel(sort: PartSort) = stringResource(
    when (sort) {
        PartSort.NUMBER -> Res.string.sort_number
        PartSort.DOWNLOADED -> Res.string.sort_downloaded
        PartSort.PROGRESS -> Res.string.sort_progress
        PartSort.SPEED -> Res.string.sort_speed
    }
)
