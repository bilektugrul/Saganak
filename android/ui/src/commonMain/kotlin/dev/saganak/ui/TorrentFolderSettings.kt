package dev.saganak.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import dev.saganak.data.Settings
import dev.saganak.data.StorageKind
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource

@Composable
internal fun TorrentExcludedRow(s: Settings, update: Update) = SettingField(
    s.torrentExcludedNames.joinToString("\n"), Res.string.settings_torrent_excluded, Res.string.settings_torrent_excluded_desc, lines = 3,
) { v -> update { it.copy(torrentExcludedNames = v.lines().map(String::trim).filter(String::isNotEmpty)) } }

/** What kind of folder a torrent folder setting names. */
internal fun folderKind(dir: String): StorageKind = if (dir.startsWith("content://")) StorageKind.SAF else StorageKind.PATH

/** The folder the user chose as such a setting keeps it; null for the default one. */
private fun chosenFolder(kind: StorageKind, ref: String?): String? = ref.takeIf { kind == StorageKind.PATH || kind == StorageKind.SAF }

@Composable
internal fun TorrentFolderRows(s: Settings, update: Update) {
    val platform = LocalPlatformUi.current
    var choosing by remember { mutableStateOf<((String?) -> Unit)?>(null) }
    val shown = { dir: String? -> dir?.let { platform.describeLocation(folderKind(it), it) } }
    NavRow(
        stringResource(Res.string.settings_torrent_folder),
        shown(s.torrentDir) ?: stringResource(Res.string.settings_torrent_folder_default),
    ) { choosing = { dir -> update { it.copy(torrentDir = dir) } } }
    ToggleRow(
        stringResource(Res.string.settings_torrent_incomplete), s.torrentIncompleteDir != null,
        shown(s.torrentIncompleteDir) ?: stringResource(Res.string.settings_torrent_incomplete_desc),
    ) { on ->
        if (on) choosing = { dir -> update { it.copy(torrentIncompleteDir = dir) } } else update { it.copy(torrentIncompleteDir = null) }
    }
    choosing?.let { choose ->
        platform.LocationChooser(
            hideDefault = s.hideDefaultFolder,
            onChosen = { kind, ref -> choose(chosenFolder(kind, ref)); choosing = null },
            onDismiss = { choosing = null },
        )
    }
}
