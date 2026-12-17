package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.saganak.data.DownloadItem
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource
import dev.saganak.core.ffi.FfiDiagnosis

private val STEP_TITLES = mapOf(
    "NAME" to (Res.string.diag_name_ok to Res.string.diag_name_failed),
    "CONNECT" to (Res.string.diag_connect_ok to Res.string.diag_connect_failed),
    "REQUEST" to (Res.string.diag_request_ok to Res.string.diag_request_failed),
)

private val ADVICE: Map<String, Pair<StringResource, StringResource>> = mapOf(
    "FINE" to (Res.string.diag_fine_title to Res.string.diag_fine),
    "ADDRESS" to (Res.string.diag_address_title to Res.string.diag_address),
    "DOH" to (Res.string.diag_doh_title to Res.string.diag_doh),
    "UNREACHABLE" to (Res.string.diag_unreachable_title to Res.string.diag_unreachable),
    "PROXY" to (Res.string.diag_proxy_title to Res.string.diag_proxy),
    "SECURE" to (Res.string.diag_secure_title to Res.string.diag_secure),
    "FORBIDDEN" to (Res.string.diag_forbidden_title to Res.string.diag_forbidden),
    "GONE" to (Res.string.diag_gone_title to Res.string.diag_gone),
    "TOO_MANY" to (Res.string.diag_too_many_title to Res.string.diag_too_many),
    "SERVER" to (Res.string.diag_server_title to Res.string.diag_server),
    "BOT" to (Res.string.diag_bot_title to Res.string.diag_bot),
    "SLOW" to (Res.string.diag_slow_title to Res.string.diag_slow),
)

/** Why the download's server can't be reached: each step with its result, then what to do. */
@Composable
fun DiagnoseDialog(vm: MainViewModel, item: DownloadItem, onDismiss: () -> Unit) {
    var run by remember { mutableIntStateOf(0) }
    var result by remember { mutableStateOf<FfiDiagnosis?>(null) }
    LaunchedEffect(run) {
        result = null
        result = vm.diagnose(item.url, item.id)
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.diag_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(item.url, style = MaterialTheme.typography.bodySmall, maxLines = 2)
                val r = result
                if (r == null) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        Spacer(Modifier.width(12.dp))
                        Text(stringResource(Res.string.diag_checking))
                    }
                } else {
                    r.steps.forEach { step ->
                        Row(verticalAlignment = Alignment.Top) {
                            Icon(
                                if (step.ok) Icons.Default.Check else Icons.Default.Close,
                                null,
                                tint = if (step.ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                val titles = STEP_TITLES[step.kind]
                                if (titles != null) Text(stringResource(if (step.ok) titles.first else titles.second), style = MaterialTheme.typography.titleSmall)
                                if (step.detail.isNotEmpty()) Text(step.detail, style = MaterialTheme.typography.bodySmall)
                            }
                            Text("${step.millis} ms", style = MaterialTheme.typography.bodySmall)
                        }
                    }
                    ADVICE[r.advice]?.let { (title, text) ->
                        Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer)) {
                            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(stringResource(title), style = MaterialTheme.typography.titleSmall)
                                Text(stringResource(text), style = MaterialTheme.typography.bodyMedium)
                            }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.collector_close)) } },
        dismissButton = { TextButton(enabled = result != null, onClick = { run++ }) { Text(stringResource(Res.string.diag_again)) } },
    )
}
