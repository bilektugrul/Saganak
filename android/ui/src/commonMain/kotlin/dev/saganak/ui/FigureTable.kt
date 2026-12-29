package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp

/** A labelled value with a [note] under it. [tip] says what it means and shows on a tap. */
internal data class Figure(val label: String, val value: String, val note: String? = null, val tip: String? = null)

/** Two figures in a row, or one on a narrow screen and with large text. */
@Composable
internal fun FigureTable(figures: List<Figure>, modifier: Modifier = Modifier) = BoxWithConstraints(modifier.fillMaxWidth()) {
    val columns = if (maxWidth < 308.dp || LocalDensity.current.fontScale > 1.3f) 1 else 2
    Column {
        figures.chunked(columns).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                row.forEach { FigureCell(it, Modifier.weight(1f)) }
                if (row.size < columns) Spacer(Modifier.weight(1f))
            }
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                repeat(row.size) { HorizontalDivider(Modifier.weight(1f), color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f)) }
                if (row.size < columns) Spacer(Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun FigureCell(figure: Figure, modifier: Modifier) {
    val colors = MaterialTheme.colorScheme
    var explained by rememberSaveable(figure.label) { mutableStateOf(false) }
    val cell = if (figure.tip == null) modifier.semantics(mergeDescendants = true) {} else modifier.clickable { explained = !explained }
    Column(cell.heightIn(min = 48.dp).padding(vertical = 8.dp), Arrangement.spacedBy(2.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(figure.label, Modifier.weight(1f, fill = false), style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
            if (figure.tip != null) Icon(Icons.Outlined.Info, null, Modifier.size(12.dp), tint = colors.onSurfaceVariant)
        }
        SelectionContainer { Text(figure.value, style = MaterialTheme.typography.bodyLarge) }
        figure.note?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant) }
        if (explained && figure.tip != null) Text(figure.tip, style = MaterialTheme.typography.bodySmall, color = colors.primary)
    }
}

@Composable
internal fun FigureTitle(text: String, modifier: Modifier = Modifier) = Text(
    text, modifier.padding(top = 16.dp, bottom = 4.dp),
    style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold, color = MaterialTheme.colorScheme.primary,
)
