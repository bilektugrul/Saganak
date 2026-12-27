package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.saganak.core.DownloadController
import dev.saganak.core.ffi.CoreInterface
import dev.saganak.core.ffi.FfiTorrentList
import dev.saganak.core.ffi.FfiTorrentNetwork
import dev.saganak.core.ffi.announceAddressAllowed
import dev.saganak.data.Settings
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

private const val LARGEST_LIST = 64 * 1024 * 1024
private const val MILLION = 1_000_000

@Composable
private fun Hint(text: String, wrong: Boolean = false) = Text(
    text, style = MaterialTheme.typography.bodySmall,
    color = if (wrong) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
)

@Composable
internal fun SettingField(
    value: String, label: StringResource, hint: StringResource?, placeholder: String = "",
    enabled: Boolean = true, wrong: Boolean = false, lines: Int = 1, onChange: (String) -> Unit,
) {
    var text by remember { mutableStateOf(value) }
    // Reset from outside, as by the button at the end of the page.
    LaunchedEffect(value) { if (value.isEmpty()) text = "" }
    OutlinedTextField(
        text, { text = it; onChange(it) },
        label = { Text(stringResource(label)) },
        placeholder = { Text(placeholder) },
        supportingText = hint?.let { { Text(stringResource(it)) } },
        enabled = enabled, isError = wrong,
        singleLine = lines == 1, minLines = lines, maxLines = if (lines == 1) 1 else 10,
        modifier = Modifier.fillMaxWidth().settingAnchor(stringResource(label)),
    )
}

@Composable
private fun torrentNetwork(controller: DownloadController, vararg keys: Any?): FfiTorrentNetwork? {
    val state by refreshed<FfiTorrentNetwork?>(null, *keys) { controller.torrents.torrentNetwork() }
    return state
}

/** What the port is doing, and the ways to have the router open it. */
@Composable
internal fun TorrentPortRows(controller: DownloadController, s: Settings, update: Update) {
    val network = torrentNetwork(controller, s.torrentNatpmp)
    val natpmp = Res.string.settings_torrent_natpmp
    ToggleRow(stringResource(natpmp), s.torrentNatpmp, stringResource(Res.string.settings_torrent_natpmp_desc), !s.torrentAnonymous) { v ->
        update { it.copy(torrentNatpmp = v) }
    }
    when (network?.portMapping) {
        "OPEN" -> Hint(stringResource(Res.string.torrent_port_open))
        "FAILED" -> Hint(stringResource(Res.string.torrent_port_not_open))
    }
    ToggleRow(stringResource(Res.string.settings_torrent_upnp), s.torrentUpnp, stringResource(Res.string.settings_torrent_upnp_desc), !s.torrentAnonymous) { v ->
        update { it.copy(torrentUpnp = v) }
    }
}

@Composable
internal fun TorrentPrivacyRows(s: Settings, update: Update) {
    ToggleRow(stringResource(Res.string.settings_torrent_anonymous), s.torrentAnonymous, stringResource(Res.string.settings_torrent_anonymous_desc)) { v ->
        update { it.copy(torrentAnonymous = v) }
    }
    val wrong = s.torrentAnnounceIp.isNotBlank() && !remember(s.torrentAnnounceIp) { announceAddressAllowed(s.torrentAnnounceIp) }
    SettingField(
        s.torrentAnnounceIp, Res.string.settings_torrent_announce_ip,
        if (wrong) Res.string.settings_torrent_announce_ip_wrong else Res.string.settings_torrent_announce_ip_desc,
        enabled = !s.torrentAnonymous, wrong = wrong,
    ) { v -> update { it.copy(torrentAnnounceIp = v.trim()) } }
}

/** What came of reading a list, and a button to read it again. */
@Composable
private fun ListState(list: FfiTorrentList, read: StringResource, without: StringResource, blocked: Long, again: () -> Unit) {
    val readAt = list.readAt
    Column {
        if (readAt != null) {
            val parts = listOfNotNull(
                stringResource(read, list.count.toLong(), formatDate(readAt)),
                if (list.bad > 0u) stringResource(Res.string.torrent_list_bad, list.bad.toLong()) else null,
                if (blocked > 0) stringResource(Res.string.torrent_list_blocked, blocked) else null,
            )
            Hint(parts.joinToString(" · "))
        }
        list.error?.let { error ->
            val then = stringResource(if (readAt != null) Res.string.torrent_list_kept else without)
            Hint(stringResource(Res.string.torrent_list_failed, error) + " " + then, wrong = true)
        }
        TextButton(onClick = again, enabled = !list.reading) {
            Text(stringResource(if (list.reading) Res.string.torrent_list_updating else Res.string.torrent_list_update))
        }
    }
}

@Composable
internal fun TorrentTrackerRows(controller: DownloadController, s: Settings, update: Update) {
    val scope = rememberCoroutineScope()
    var changes by remember { mutableStateOf(0) }
    val network = torrentNetwork(controller, changes, s.torrentPublicTrackers)
    SettingField(
        s.torrentExtraTrackers, Res.string.settings_torrent_extra_trackers, Res.string.settings_torrent_extra_trackers_desc, lines = 3,
    ) { v -> update { it.copy(torrentExtraTrackers = v) } }
    ToggleRow(stringResource(Res.string.settings_torrent_public_trackers), s.torrentPublicTrackers, stringResource(Res.string.settings_torrent_public_trackers_desc)) { v ->
        update { it.copy(torrentPublicTrackers = v) }
    }
    if (!s.torrentPublicTrackers) return
    SettingField(s.torrentPublicTrackersUrl, Res.string.settings_torrent_public_url, null, "https://") { v ->
        update { it.copy(torrentPublicTrackersUrl = v.trim()) }
    }
    network?.trackers?.let { list ->
        ListState(list, Res.string.torrent_trackers_read, Res.string.torrent_trackers_without, 0) {
            scope.launch(Dispatchers.IO) {
                controller.torrents.refreshPublicTrackers()
                changes++
            }
        }
    }
}

@Composable
internal fun TorrentFilterRows(controller: DownloadController, s: Settings, update: Update) {
    val scope = rememberCoroutineScope()
    var changes by remember { mutableStateOf(0) }
    var unread by remember { mutableStateOf(false) }
    val network = torrentNetwork(controller, changes, s.torrentIpFilterUrl)
    fun change(work: (CoreInterface) -> Unit) = scope.launch {
        withContext(Dispatchers.IO) { work(controller.torrents) }
        changes++
    }
    val pick = LocalPlatformUi.current.rememberBytesPicker(LARGEST_LIST) { bytes ->
        unread = bytes == null
        if (bytes != null) change { unread = !it.importIpFilter(bytes) }
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Label(stringResource(Res.string.settings_torrent_filter))
        Hint(stringResource(Res.string.settings_torrent_filter_desc))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilledTonalButton(onClick = pick) { Text(stringResource(Res.string.settings_torrent_filter_file)) }
            if (network?.filterFile == true) {
                TextButton(onClick = { change { it.removeIpFilterFile() } }) { Text(stringResource(Res.string.settings_torrent_filter_remove)) }
            }
        }
        if (unread) Hint(stringResource(Res.string.torrent_list_unread), wrong = true)
    }
    SettingField(s.torrentIpFilterUrl, Res.string.settings_torrent_filter_url, null, "https://") { v ->
        update { it.copy(torrentIpFilterUrl = v.trim()) }
    }
    network?.filter?.let { list ->
        ListState(list, Res.string.torrent_filter_read, Res.string.torrent_filter_without, network.blocked.toLong()) {
            change { it.refreshIpFilter() }
        }
    }
    if (s.torrentIpFilterUrl.isNotEmpty()) {
        SliderRow(stringResource(Res.string.settings_torrent_filter_days), s.torrentIpFilterDays, 1..30) { v ->
            update { it.copy(torrentIpFilterDays = v) }
        }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_filter_trackers), s.torrentIpFilterTrackers) { v ->
        update { it.copy(torrentIpFilterTrackers = v) }
    }
}

@Composable
internal fun TorrentLimitRows(s: Settings, update: Update) {
    val auto = stringResource(Res.string.settings_torrent_zero_auto)
    SliderRow(stringResource(Res.string.settings_torrent_open_files), s.torrentOpenFiles, 0..256, "", auto) { v ->
        update { it.copy(torrentOpenFiles = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_hashing), s.torrentHashingThreads, 0..16, "", auto) { v ->
        update { it.copy(torrentHashingThreads = v) }
    }
    ToggleRow(stringResource(Res.string.settings_torrent_release_cache), s.torrentReleaseCache, stringResource(Res.string.settings_torrent_release_cache_desc)) { v ->
        update { it.copy(torrentReleaseCache = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_file_limit), s.torrentFileLimitMib, 1..512, " MB") { v ->
        update { it.copy(torrentFileLimitMib = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_items), (s.torrentBdecodeTokens / MILLION).coerceAtLeast(1), 1..100) { v ->
        update { it.copy(torrentBdecodeTokens = v * MILLION) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_depth), s.torrentBdecodeDepth, 10..200) { v ->
        update { it.copy(torrentBdecodeDepth = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_announces), s.torrentMaxHttpAnnounces, 8..256) { v ->
        update { it.copy(torrentMaxHttpAnnounces = v) }
    }
    SliderRow(stringResource(Res.string.settings_torrent_stop_wait), s.torrentStopTrackerTimeoutSecs, 1..30) { v ->
        update { it.copy(torrentStopTrackerTimeoutSecs = v) }
    }
}
