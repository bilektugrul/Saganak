package dev.saganak.ui

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.Card
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiSending
import dev.saganak.core.ffi.FfiSent
import dev.saganak.core.late
import dev.saganak.core.notSent
import dev.saganak.core.offerOpen
import dev.saganak.core.stateText
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

/** Something sent to a device; [now] is how its files go. */
@Composable
fun SentRow(controller: DownloadController, sent: FfiSent, now: FfiSending?, onPick: () -> Unit, modifier: Modifier = Modifier) {
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    val offer = sent.offer
    val onItsWay = offer != null && sent.state == "ACCEPTED" && !offer.failed
    val done = maxOf(offer?.done ?: 0uL, now?.done ?: 0uL).toLong()
    val size = offer?.size?.toLong() ?: 0
    Row(modifier.fillMaxWidth().padding(start = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(vertical = 4.dp)) {
            Text(
                offerTitle(sent.title, offer?.files?.toInt() ?: 1),
                style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            if (onItsWay) LinearProgressIndicator(
                progress = { if (size > 0) (done.toFloat() / size).coerceIn(0f, 1f) else 0f },
                modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp),
                drawStopIndicator = {},
            )
            Text(
                listOfNotNull(
                    sent.device,
                    if (onItsWay && now?.connected == true) "${Format.bytes(done)} / ${Format.bytes(size)} · ${speedText(now.speed.toLong())}"
                    else stringResource(sent.stateText(now)),
                    offer?.takeIf { sent.state == "DONE" }?.let { Format.bytes(size) },
                    formatDate(sent.createdAt).takeUnless { onItsWay },
                ).joinToString(" · "),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (sent.late) Row(Modifier.align(Alignment.End)) {
                Action(Res.string.action_cancel) { controller.cancelSent(sent.id) }
                Action(Res.string.sent_retry) { controller.retrySent(sent.id) }
            }
        }
        when {
            offer == null || sent.late -> Unit
            offer.pick -> Action(Res.string.sent_pick, onPick)
            sent.notSent -> Action(Res.string.sent_again) {
                scope.launch { controller.sendAgain(sent.id)?.let { platform.toast(refusedText(it, sent.device)) } }
            }
            onItsWay -> Action(Res.string.sent_stop) { controller.stopSent(sent.id) }
            sent.offerOpen -> Action(Res.string.action_cancel) { controller.cancelSent(sent.id) }
        }
    }
}

@Composable
private fun Action(text: StringResource, onClick: () -> Unit) = TextButton(onClick = onClick) { Text(stringResource(text)) }

/** Why nothing is fetched by a device that accepted files. */
@Composable
fun NotReached(device: String) {
    Card(Modifier.fillMaxWidth()) {
        Row(Modifier.padding(16.dp)) {
            Icon(Icons.Outlined.WarningAmber, null, tint = MaterialTheme.colorScheme.primary)
            Column(Modifier.padding(start = 12.dp)) {
                Text(stringResource(Res.string.device_not_reached, device), style = MaterialTheme.typography.titleSmall)
                Text(
                    stringResource(Res.string.device_not_reached_desc),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}
