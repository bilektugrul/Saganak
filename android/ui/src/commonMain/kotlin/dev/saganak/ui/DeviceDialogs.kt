package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Computer
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.PhoneAndroid
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.FfiDevice
import dev.saganak.core.ffi.FfiFound
import dev.saganak.core.ffi.FfiPairView
import dev.saganak.data.Settings
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

internal fun deviceIcon(phone: Boolean): ImageVector = if (phone) Icons.Outlined.PhoneAndroid else Icons.Outlined.Computer

/**
 * Other devices can find this one from when the person opens the page until they leave it. Coming back to it, or the screen
 * turning, doesn't turn it on again: each time would let someone else start more pairings.
 */
@Composable
internal fun FindableWhileShown(controller: DownloadController, version: String) {
    var opened by rememberSaveable { mutableStateOf(false) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        if (!opened) {
            opened = true
            controller.setFindable(true, version)
        }
        val observer = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_STOP) controller.setFindable(false, version) }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            controller.setFindable(false, version)
        }
    }
}

@Composable
internal fun DeviceRow(controller: DownloadController, device: FfiDevice) {
    val scope = rememberCoroutineScope()
    var renaming by remember { mutableStateOf(false) }
    var forgetting by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Icon(deviceIcon(device.phone), null, tint = MaterialTheme.colorScheme.primary)
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            Text(device.name, style = MaterialTheme.typography.bodyLarge, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                stringResource(Res.string.device_seen, formatDate(device.seenAt)),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        IconButton(onClick = { renaming = true }) { Icon(Icons.Outlined.Edit, stringResource(Res.string.device_rename)) }
        IconButton(onClick = { forgetting = true }) { Icon(Icons.Outlined.Delete, stringResource(Res.string.device_forget)) }
    }
    if (renaming) {
        var name by remember { mutableStateOf(device.name) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text(stringResource(Res.string.device_rename)) },
            text = { OutlinedTextField(name, { name = it }, singleLine = true, modifier = Modifier.fillMaxWidth()) },
            confirmButton = {
                TextButton(
                    enabled = name.isNotBlank(),
                    onClick = { renaming = false; scope.launch { controller.renameDevice(device.id, name) } },
                ) { Text(stringResource(Res.string.action_ok)) }
            },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
    if (forgetting) AlertDialog(
        onDismissRequest = { forgetting = false },
        title = { Text(stringResource(Res.string.device_forget_title, device.name)) },
        text = { Text(stringResource(Res.string.device_forget_desc)) },
        confirmButton = {
            TextButton(onClick = { forgetting = false; controller.forgetDevice(device.id) }) { Text(stringResource(Res.string.device_forget)) }
        },
        dismissButton = { TextButton(onClick = { forgetting = false }) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

/** The search for a device while [adding], and what a pairing asks, whichever device started it. */
@Composable
internal fun PairingDialogs(controller: DownloadController, settings: Settings, adding: Boolean, onAdding: (Boolean) -> Unit) {
    val pairing by controller.pairing.collectAsState()
    when (val p = pairing) {
        is FfiPairView.Idle -> if (adding) FindDialog(controller, onDismiss = { onAdding(false) })
        is FfiPairView.Waiting -> AlertDialog(
            onDismissRequest = controller::cancelPairing,
            properties = DialogProperties(dismissOnClickOutside = false),
            title = { Text(stringResource(Res.string.device_add)) },
            text = { Busy(stringResource(Res.string.device_connecting)) },
            confirmButton = {},
            dismissButton = { TextButton(onClick = controller::cancelPairing) { Text(stringResource(Res.string.action_cancel)) } },
        )
        is FfiPairView.Number -> NumberDialog(controller, settings, p)
        is FfiPairView.Done -> Result(controller, onAdding, stringResource(Res.string.device_paired, p.name), stringResource(Res.string.device_paired_desc))
        is FfiPairView.Failed -> Result(controller, onAdding, stringResource(Res.string.device_not_paired), stringResource(problem(p.reason)))
    }
}

private fun problem(reason: String): StringResource = when (reason) {
    "closed" -> Res.string.device_closed
    "busy" -> Res.string.device_busy
    "timeout" -> Res.string.device_timeout
    "unreachable" -> Res.string.device_unreachable
    "version" -> Res.string.device_version
    "full" -> Res.string.device_full
    "store" -> Res.string.device_store
    "network" -> Res.string.device_no_network
    else -> Res.string.device_refused
}

@Composable
private fun Busy(text: String) = Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
    CircularProgressIndicator(Modifier.size(24.dp))
    Text(text)
}

@Composable
private fun Result(controller: DownloadController, onAdding: (Boolean) -> Unit, title: String, text: String) {
    val close = {
        onAdding(false)
        controller.cancelPairing()
    }
    AlertDialog(
        onDismissRequest = close,
        title = { Text(title) },
        text = { Text(text) },
        confirmButton = { TextButton(onClick = close) { Text(stringResource(Res.string.action_close)) } },
    )
}

@Composable
private fun NumberDialog(controller: DownloadController, settings: Settings, view: FfiPairView.Number) = AlertDialog(
    onDismissRequest = controller::cancelPairing,
    properties = DialogProperties(dismissOnClickOutside = false),
    title = { Text(stringResource(Res.string.device_compare)) },
    text = {
        Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text(stringResource(Res.string.device_compare_desc, view.name))
            Text(
                view.number,
                style = MaterialTheme.typography.displayMedium,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth()
                    .semantics { contentDescription = view.number.filter(Char::isDigit).toList().joinToString(" ") },
            )
            val small = MaterialTheme.typography.bodySmall
            Text(stringResource(if (settings.acceptRequests) Res.string.device_starts else Res.string.device_waits), style = small)
            if (!settings.receiveLinks) Text(stringResource(Res.string.device_turns_on), style = small)
        }
    },
    confirmButton = {
        if (view.confirmed) Text(stringResource(Res.string.device_waiting_there, view.name), Modifier.padding(8.dp))
        else TextButton(onClick = { controller.answerPairing(true) }) { Text(stringResource(Res.string.device_same)) }
    },
    dismissButton = {
        TextButton(onClick = { controller.answerPairing(false) }) {
            Text(stringResource(if (view.confirmed) Res.string.action_cancel else Res.string.device_not_same))
        }
    },
)

@Composable
private fun FindDialog(controller: DownloadController, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var search by remember { mutableIntStateOf(0) }
    var searching by remember { mutableStateOf(true) }
    var noNetwork by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf(emptyList<FfiFound>()) }
    var address by rememberSaveable { mutableStateOf("") }
    var failure by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(search) {
        val current = search
        searching = true
        found = emptyList()
        noNetwork = controller.findDevices { device ->
            scope.launch { if (search == current) found = (found + device).sortedBy { it.name == null } }
        } == "network"
        searching = false
    }
    val pair = { to: String ->
        failure = null
        scope.launch { failure = controller.pairWith(to) }
        Unit
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.device_add)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(stringResource(Res.string.device_add_desc))
                Column(Modifier.heightIn(min = 96.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    found.forEach { FoundRow(it, pair) }
                    if (searching) Busy(stringResource(Res.string.device_searching))
                    else if (found.isEmpty()) {
                        Text(stringResource(if (noNetwork) Res.string.device_no_network else Res.string.device_none))
                    }
                }
                OutlinedTextField(
                    address, { address = it; failure = null }, label = { Text(stringResource(Res.string.device_enter_address)) },
                    placeholder = { Text("192.168.1.20") }, singleLine = true, isError = failure != null,
                    supportingText = failure?.let { { Text(stringResource(if (it == "address") Res.string.device_address_wrong else problem(it))) } },
                    modifier = Modifier.fillMaxWidth(),
                )
                if (!searching) TextButton(onClick = { search++ }) { Text(stringResource(Res.string.device_search_again)) }
            }
        },
        confirmButton = { TextButton(enabled = address.isNotBlank(), onClick = { pair(address) }) { Text(stringResource(Res.string.device_connect)) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
private fun FoundRow(device: FfiFound, onPick: (String) -> Unit) {
    val name = device.name
    val quiet = MaterialTheme.colorScheme.onSurfaceVariant
    Row(
        Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable(enabled = name != null) { onPick(device.address) }
            .heightIn(min = 48.dp).padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(deviceIcon(device.phone), null, tint = if (name != null) MaterialTheme.colorScheme.primary else quiet)
        Column(Modifier.padding(start = 12.dp)) {
            Text(name ?: device.address, style = MaterialTheme.typography.bodyLarge, color = if (name != null) MaterialTheme.colorScheme.onSurface else quiet)
            Text(
                if (name != null) device.address else stringResource(Res.string.device_open_there),
                style = MaterialTheme.typography.bodySmall, color = quiet,
            )
        }
    }
}
