package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedCard
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.data.NetColumn
import dev.saganak.data.NetType
import dev.saganak.data.TransferKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource

/** The networks whose rule keeps a download waiting, from `DownloadController.holds`; none while it waits for a connection. */
fun heldColumns(hold: List<String>?): List<NetColumn> = hold.orEmpty().mapNotNull { name -> NetColumn.entries.firstOrNull { it.name == name } }

/** They are in words, or null when no rule holds the download. */
@Composable
internal fun heldText(hold: List<String>?): String? =
    heldColumns(hold).takeIf { it.isNotEmpty() }?.map { stringResource(networkName(it)) }?.joinToString(", ")

/** The network rule only this download has; null when it follows the one in settings or is finished. */
@Composable
internal fun ownRuleText(item: DownloadItem): String? {
    val types = item.allowedNetworks?.takeIf { item.followsOwnRule } ?: return null
    if (types.size == NetType.entries.size && !item.avoidMetered && !item.avoidPublic) return stringResource(Res.string.rule_everywhere)
    val allowed = NetColumn.entries.filter {
        when (it) {
            NetColumn.METERED -> !item.avoidMetered
            NetColumn.PUBLIC -> !item.avoidPublic
            else -> it.type == null || it.type in types
        }
    }
    return allowed.map { stringResource(columnTitle(it)) }.joinToString(", ")
}

/** Says which network rule keeps a download or its sharing waiting, and offers what can be done. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun HoldCard(vm: MainViewModel, item: DownloadItem, onOpenRules: (String) -> Unit) {
    val holds by vm.controller.holds.collectAsStateWithLifecycle()
    val networks = heldText(holds[item.id]) ?: return
    val sharing = item.status == DownloadStatus.COMPLETED
    val kind = if (sharing) TransferKind.SHARE else if (item.isTorrent) TransferKind.TORRENT else TransferKind.WEB
    val rules = stringResource(Res.string.settings_network_rules)
    OutlinedCard(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.large) {
        Column(Modifier.padding(16.dp, 16.dp, 16.dp, 4.dp), Arrangement.spacedBy(4.dp)) {
            Text(
                stringResource(if (sharing) Res.string.rule_holds_sharing_because else Res.string.rule_holds_because, networks),
                style = MaterialTheme.typography.titleSmall,
            )
            Text(
                if (item.followsOwnRule) stringResource(Res.string.rule_own_holds) else stringResource(Res.string.rule_off_here, stringResource(rowName(kind))),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FlowRow {
                if (!sharing) TextButton({ vm.controller.runOnAnyNetwork(listOf(item.id)) }) { Text(stringResource(Res.string.action_run_anyway)) }
                if (item.followsOwnRule) TextButton({ vm.controller.followNetworkRules(item.id) }) { Text(stringResource(Res.string.action_follow_rule)) }
                else TextButton({ onOpenRules(rules) }) { Text(rules) }
            }
        }
    }
}
