package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiRefusedFiles
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.getString
import org.jetbrains.compose.resources.stringResource

/** Sends to a paired device and says how that went; gets its id and gives the reason when it wasn't taken. */
typealias DeviceSend = suspend (device: String) -> String?

/** The same for files. */
typealias FileSend = suspend (device: String) -> FfiRefusedFiles?

/** Asks which paired device to send to, also when there is only one. */
@Composable
fun rememberDeviceSender(controller: DownloadController, onSent: () -> Unit): (DeviceSend) -> Unit {
    val ask = rememberSender(controller, Res.string.device_send, onSent)
    return { action -> ask { device -> action(device)?.let { FfiRefusedFiles(it, null) } } }
}

/** The same for files. */
@Composable
fun rememberFileSender(controller: DownloadController, onSent: () -> Unit): (FileSend) -> Unit =
    rememberSender(controller, Res.string.device_send_file, onSent)

@Composable
private fun rememberSender(controller: DownloadController, title: StringResource, onSent: () -> Unit): (FileSend) -> Unit {
    val devices by controller.devices.collectAsState()
    val platform = LocalPlatformUi.current
    val scope = rememberCoroutineScope()
    var asking by remember { mutableStateOf<FileSend?>(null) }

    fun send(device: FfiDevice, action: FileSend) {
        asking = null
        scope.launch {
            val refused = action(device.id)
            val text = when (refused?.reason) {
                null -> Res.string.device_sent
                "full" -> Res.string.device_send_full
                "unreadable" -> Res.string.send_unreadable
                else -> Res.string.device_send_failed
            }
            platform.toast(getString(text, refused?.file ?: device.name))
            if (refused == null) onSent()
        }
    }

    asking?.let { action ->
        AlertDialog(
            onDismissRequest = { asking = null },
            title = { Text(stringResource(title)) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    devices.forEach { device ->
                        Row(
                            Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable { send(device, action) }
                                .heightIn(min = 48.dp).padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(deviceIcon(device.kind), null, tint = MaterialTheme.colorScheme.primary)
                            Text(device.name, Modifier.padding(start = 12.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            },
            confirmButton = {},
            dismissButton = { TextButton(onClick = { asking = null }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
    return { action -> asking = action }
}

/** Null without a paired device. */
@Composable
fun sendLabel(controller: DownloadController): String? {
    val devices by controller.devices.collectAsState()
    return if (devices.isEmpty()) null else stringResource(Res.string.device_send)
}

@Composable
fun SendButton(controller: DownloadController, enabled: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val label = sendLabel(controller) ?: return
    TextButton(onClick = onClick, enabled = enabled, modifier = modifier) { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) }
}
