package dev.saganak.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Lan
import androidx.compose.material.icons.outlined.SignalCellularAlt
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material3.Checkbox
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import dev.saganak.core.NetworkMonitor
import dev.saganak.data.DefaultNetworkRules
import dev.saganak.data.NetColumn
import dev.saganak.data.NetType
import dev.saganak.data.NetworkRule
import dev.saganak.data.TransferKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

private val CellWidth = 64.dp
private val NameWidth = 120.dp

internal fun rowName(kind: TransferKind): StringResource = when (kind) {
    TransferKind.WEB -> Res.string.rule_web
    TransferKind.TORRENT -> Res.string.rule_torrent
    TransferKind.SHARE -> Res.string.rule_share
    TransferKind.RECEIVE -> Res.string.rule_receive
    TransferKind.SEND -> Res.string.rule_send
}

internal fun columnTitle(column: NetColumn): StringResource = when (column) {
    NetColumn.WIRED -> Res.string.net_wired
    NetColumn.WIFI -> Res.string.net_wifi
    NetColumn.CELLULAR -> Res.string.rule_column_cellular
    NetColumn.PUBLIC -> Res.string.rule_column_public
    NetColumn.METERED -> Res.string.rule_column_metered
}

/** The network a column stands for, in the middle of a sentence. */
fun networkName(column: NetColumn): StringResource = when (column) {
    NetColumn.WIRED -> Res.string.net_hold_wired
    NetColumn.WIFI -> Res.string.net_hold_wifi
    NetColumn.CELLULAR -> Res.string.net_hold_cellular
    NetColumn.PUBLIC -> Res.string.net_hold_public
    NetColumn.METERED -> Res.string.net_hold_metered
}

/** The columns a phone can tell apart, and any other that fits the network or was changed: such a rule must be seen. */
private fun shownColumns(rules: Map<TransferKind, NetworkRule>, fitting: List<NetColumn>): List<NetColumn> = NetColumn.entries.filter { column ->
    column == NetColumn.WIFI || column == NetColumn.CELLULAR || column == NetColumn.METERED || column in fitting ||
        TransferKind.entries.any { rules.getValue(it).allows(column) != DefaultNetworkRules.getValue(it).allows(column) }
}

/** Which transfers may run on which networks. On a narrow screen or with large text each row's networks go below it. */
@Composable
internal fun NetworkRulesTable(
    rules: Map<TransferKind, NetworkRule>,
    network: NetworkMonitor.State,
    onChange: (TransferKind, NetColumn, Boolean) -> Unit,
) {
    val fitting = if (network.connected) network.columns else emptyList()
    val columns = shownColumns(rules, fitting)
    val colors = MaterialTheme.colorScheme
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val stacked = LocalDensity.current.fontScale > 1.3f || maxWidth < NameWidth + CellWidth * columns.size
        Column(Modifier.fillMaxWidth().clip(MaterialTheme.shapes.medium).border(1.dp, colors.outlineVariant, MaterialTheme.shapes.medium)) {
            NetworkNow(network)
            if (!stacked) TableHead(columns, fitting)
            for (kind in TransferKind.entries) {
                val rule = rules.getValue(kind)
                val runs = network.connected && fitting.all(rule::allows)
                HorizontalDivider()
                if (stacked) StackedRow(kind, rule, runs, columns, fitting, onChange)
                else TableRow(kind, rule, runs, columns, fitting, onChange)
            }
            RuleNotes(rules, columns)
        }
    }
}

@Composable
private fun NetworkNow(network: NetworkMonitor.State) {
    Row(Modifier.fillMaxWidth().padding(16.dp, 12.dp), Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
        val icon = when (network.type) {
            NetType.WIFI -> Icons.Outlined.Wifi
            NetType.CELLULAR -> Icons.Outlined.SignalCellularAlt
            else -> Icons.Outlined.Lan
        }
        Icon(icon, null)
        val names = network.columns.map { stringResource(networkName(it)) }
        Text(
            when {
                !network.connected -> stringResource(Res.string.rule_now_offline)
                names.isEmpty() -> stringResource(Res.string.rule_now_unknown)
                else -> stringResource(Res.string.rule_now, names.joinToString(" · "))
            },
            style = MaterialTheme.typography.bodyLarge,
        )
    }
}

@Composable
private fun fitColor(fits: Boolean): Color = if (fits) MaterialTheme.colorScheme.primary.copy(alpha = 0.12f) else Color.Transparent

@Composable
private fun TableHead(columns: List<NetColumn>, fitting: List<NetColumn>) {
    val style = MaterialTheme.typography.labelMedium
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    val kinds = columns.count { it.type != null }
    HorizontalDivider()
    Row(Modifier.fillMaxWidth().padding(top = 8.dp), Arrangement.End, Alignment.Bottom) {
        Text(stringResource(Res.string.rule_connection), Modifier.width(CellWidth * kinds), quiet, style = style, textAlign = TextAlign.Center)
        if (kinds < columns.size) {
            Text(stringResource(Res.string.rule_quality), Modifier.width(CellWidth * (columns.size - kinds)), quiet, style = style, textAlign = TextAlign.Center)
        }
    }
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), Arrangement.End) {
        for (column in columns) {
            val fits = column in fitting
            Box(Modifier.width(CellWidth).fillMaxHeight().background(fitColor(fits)).padding(2.dp, 8.dp), Alignment.Center) {
                Text(
                    stringResource(columnTitle(column)),
                    color = if (fits) MaterialTheme.colorScheme.onSurface else quiet,
                    fontWeight = if (fits) FontWeight.Bold else null,
                    style = style,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

@Composable
private fun RowTitle(kind: TransferKind, runs: Boolean, modifier: Modifier) {
    Column(modifier) {
        Text(stringResource(rowName(kind)), style = MaterialTheme.typography.bodyLarge)
        Text(
            stringResource(if (runs) Res.string.rule_runs else Res.string.rule_waits),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun cellName(kind: TransferKind, column: NetColumn, fits: Boolean): String {
    val name = stringResource(Res.string.rule_cell, stringResource(rowName(kind)), stringResource(columnTitle(column)))
    return if (fits) stringResource(Res.string.rule_cell, name, stringResource(Res.string.rule_current)) else name
}

@Composable
private fun TableRow(
    kind: TransferKind, rule: NetworkRule, runs: Boolean, columns: List<NetColumn>, fitting: List<NetColumn>,
    onChange: (TransferKind, NetColumn, Boolean) -> Unit,
) {
    Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min), verticalAlignment = Alignment.CenterVertically) {
        RowTitle(kind, runs, Modifier.weight(1f).padding(start = 16.dp, top = 8.dp, end = 4.dp, bottom = 8.dp))
        for (column in columns) {
            val fits = column in fitting
            val name = cellName(kind, column, fits)
            Box(
                Modifier.width(CellWidth).heightIn(min = 56.dp).fillMaxHeight().background(fitColor(fits))
                    .toggleable(rule.allows(column), role = Role.Checkbox) { onChange(kind, column, it) }
                    .semantics { contentDescription = name },
                Alignment.Center,
            ) {
                Checkbox(rule.allows(column), null)
            }
        }
    }
}

@Composable
private fun StackedRow(
    kind: TransferKind, rule: NetworkRule, runs: Boolean, columns: List<NetColumn>, fitting: List<NetColumn>,
    onChange: (TransferKind, NetColumn, Boolean) -> Unit,
) {
    RowTitle(kind, runs, Modifier.fillMaxWidth().padding(16.dp, 8.dp))
    for (column in columns) {
        val fits = column in fitting
        val name = cellName(kind, column, fits)
        Row(
            Modifier.fillMaxWidth().heightIn(min = 48.dp).background(fitColor(fits))
                .toggleable(rule.allows(column), role = Role.Checkbox) { onChange(kind, column, it) }
                .semantics { contentDescription = name }
                .padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(stringResource(columnTitle(column)), Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
            Checkbox(rule.allows(column), null)
        }
    }
}

@Composable
private fun RuleNotes(rules: Map<TransferKind, NetworkRule>, columns: List<NetColumn>) {
    val metered = TransferKind.entries.filter { kind -> rules.getValue(kind).let { it.allows(NetColumn.CELLULAR) && !it.allows(NetColumn.METERED) } }
    val nowhere = TransferKind.entries.filter { kind -> columns.none { it.type != null && rules.getValue(kind).allows(it) } }
    for ((text, kinds) in listOf(Res.string.rule_note_mobile to metered, Res.string.rule_note_nowhere to nowhere)) {
        if (kinds.isEmpty()) continue
        val names = kinds.map { stringResource(rowName(it)) }
        HorizontalDivider()
        Row(Modifier.fillMaxWidth().padding(16.dp, 12.dp), Arrangement.spacedBy(12.dp)) {
            val quiet = MaterialTheme.colorScheme.onSurfaceVariant
            Icon(Icons.Outlined.Info, null, tint = quiet)
            Text(stringResource(text, names.joinToString(", ")), color = quiet, style = MaterialTheme.typography.bodySmall)
        }
    }
}
