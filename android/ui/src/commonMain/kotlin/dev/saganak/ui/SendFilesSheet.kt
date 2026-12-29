package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiRefusedFiles
import dev.saganak.engine.FileNames
import dev.saganak.engine.Format
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.getString
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

/** The most files that can be sent at once. */
const val MAX_SENT_FILES = 100

private const val FOLDED_FILES = 2

/** A device seen this lately is most likely still there. */
private const val NEAR_MS = 5 * 60_000L

class FileToSend(val name: String, val size: Long)

/** Files a device is asked for; [close] is called once they are sent or given up. */
class FilesToSend(
    val files: List<FileToSend>,
    /** The device chosen from the start. */
    val device: String? = null,
    val onSent: () -> Unit = {},
    val close: () -> Unit = {},
    val send: suspend (device: String) -> FfiRefusedFiles?,
)

internal suspend fun refusedText(refused: FfiRefusedFiles, device: String): String = when (refused.reason) {
    "unreadable" -> getString(Res.string.send_unreadable, refused.file.orEmpty())
    "many" -> getString(Res.string.send_files_most)
    "old" -> getString(Res.string.device_cannot_receive)
    "full" -> getString(Res.string.device_send_full, device)
    else -> getString(Res.string.device_send_failed, device)
}

/** Asks which paired devices get the files. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SendFilesSheet(vm: MainViewModel, request: FilesToSend) {
    val devices by vm.controller.devices.collectAsState()
    val platform = LocalPlatformUi.current
    var busy by remember { mutableStateOf(false) }
    var chosen by remember {
        val able = devices.filter { it.files != false }
        mutableStateOf(able.filter { it.id == request.device || able.size == 1 }.map { it.id }.toSet())
    }

    fun send() {
        busy = true
        vm.sendFiles(request, devices.filter { it.id in chosen }) { taken, refused ->
            busy = false
            chosen = chosen - taken.map { it.id }.toSet()
            platform.toast(
                refused?.let { (device, why) -> refusedText(why, device.name) }
                    ?: getString(Res.string.device_sent, taken.joinToString(", ") { it.name }),
            )
        }
    }

    ModalBottomSheet(onDismissRequest = { vm.closeSend(request) }, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp)) {
            Text(stringResource(Res.string.send_files_title), style = MaterialTheme.typography.headlineSmall)
            val count = request.files.size
            Text(
                pluralStringResource(Res.plurals.files_count, count, count) + " · " + Format.bytes(request.files.sumOf { it.size }),
                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()).padding(top = 12.dp)) {
                FileNamesList(request.files)
                HorizontalDivider(Modifier.padding(vertical = 8.dp))
                devices.forEach { device ->
                    DeviceChoice(device, device.id in chosen) { on -> chosen = if (on) chosen + device.id else chosen - device.id }
                }
            }
            Text(
                stringResource(Res.string.send_files_note),
                Modifier.padding(top = 12.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(Modifier.align(Alignment.End).padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = { vm.closeSend(request) }) { Text(stringResource(Res.string.action_cancel)) }
                Button(onClick = ::send, enabled = !busy && chosen.isNotEmpty()) { Text(stringResource(Res.string.send_files_send)) }
            }
        }
    }
}

@Composable
private fun FileNamesList(files: List<FileToSend>) {
    var unfolded by remember { mutableStateOf(files.size <= FOLDED_FILES + 1) }
    val shown = if (unfolded) files else files.take(FOLDED_FILES)
    shown.forEach { file ->
        Row(Modifier.fillMaxWidth().heightIn(min = 36.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(categoryIcon(FileNames.categoryOf(file.name)), null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(
                file.name, Modifier.weight(1f).padding(horizontal = 12.dp),
                style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            Text(Format.bytes(file.size), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
    val more = files.size - shown.size
    if (more > 0) TextButton(onClick = { unfolded = true }, modifier = Modifier.padding(start = 24.dp)) {
        Text(pluralStringResource(Res.plurals.request_more_files, more, more))
    }
}

@Composable
private fun DeviceChoice(device: FfiDevice, chosen: Boolean, onChange: (Boolean) -> Unit) {
    val able = device.files != false
    val near = System.currentTimeMillis() - device.seenAt < NEAR_MS
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp)
            .toggleable(chosen && able, enabled = able, role = Role.Checkbox, onValueChange = onChange)
            .alpha(if (able) 1f else 0.6f),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(deviceIcon(device.kind), null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f).padding(horizontal = 16.dp)) {
            Text(device.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                when {
                    !able -> stringResource(Res.string.device_cannot_receive)
                    near -> stringResource(Res.string.device_seen, formatDate(device.seenAt))
                    else -> stringResource(Res.string.device_seen_later, formatDate(device.seenAt))
                },
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Checkbox(checked = chosen && able, onCheckedChange = null, enabled = able)
    }
}
