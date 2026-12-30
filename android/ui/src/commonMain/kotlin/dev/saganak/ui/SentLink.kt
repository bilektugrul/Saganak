package dev.saganak.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.late
import dev.saganak.core.stateText
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource

/** A link sent to a device. */
@Composable
fun SentLink(controller: DownloadController, sent: FfiSent, modifier: Modifier = Modifier) {
    Column(modifier.fillMaxWidth().padding(start = 8.dp, top = 4.dp, bottom = 4.dp)) {
        Text(sent.title, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            listOf(sent.device, stringResource(sent.stateText()), formatDate(sent.createdAt)).joinToString(" · "),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (sent.late) Row(Modifier.align(Alignment.End)) {
            TextButton(onClick = { controller.cancelSent(sent.id) }) { Text(stringResource(Res.string.action_cancel)) }
            TextButton(onClick = { controller.retrySent(sent.id) }) { Text(stringResource(Res.string.sent_retry)) }
        }
    }
}
