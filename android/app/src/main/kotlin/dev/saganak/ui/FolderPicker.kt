package dev.saganak.ui

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.FolderOff
import androidx.compose.material.icons.outlined.FolderSpecial
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.SdStorage
import androidx.compose.material.icons.outlined.Visibility
import androidx.compose.material.icons.outlined.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.saganak.data.StorageKind
import dev.saganak.storage.Folders
import dev.saganak.storage.StorageManager
import java.io.File

/** Location options: default, in-app folder picker, system picker (SAF), private vault. */
@Composable
fun LocationChooserDialog(
    storage: StorageManager,
    hideDefault: Boolean,
    onChosen: (StorageKind, String?) -> Unit,
    onDismiss: () -> Unit,
) {
    var picker by remember { mutableStateOf(false) }
    val saf = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri != null) {
            storage.persistTree(uri)
            onChosen(StorageKind.SAF, uri.toString())
        }
    }
    if (picker) {
        FolderPickerDialog(
            storage = storage,
            onPick = { onChosen(StorageKind.PATH, it.absolutePath) },
            onDismiss = { picker = false },
        )
        return
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.location_title)) },
        text = {
            Column {
                LocationOption(Icons.Outlined.FolderSpecial, stringResource(Res.string.location_default), storage.describe(StorageKind.DEFAULT, storage.defaultDir(hideDefault).absolutePath)) {
                    onChosen(StorageKind.DEFAULT, null)
                }
                LocationOption(Icons.Outlined.Folder, stringResource(Res.string.location_browse), stringResource(Res.string.location_browse_desc)) {
                    picker = true
                }
                LocationOption(Icons.Outlined.SdStorage, stringResource(Res.string.location_saf), stringResource(Res.string.location_saf_desc)) {
                    saf.launch(null)
                }
                LocationOption(Icons.Outlined.Lock, stringResource(Res.string.location_vault), stringResource(Res.string.location_vault_desc)) {
                    onChosen(StorageKind.VAULT, null)
                }
            }
        },
        confirmButton = {},
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) } },
    )
}

@Composable
private fun LocationOption(icon: androidx.compose.ui.graphics.vector.ImageVector, title: String, desc: String, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc, maxLines = 2, overflow = TextOverflow.Ellipsis) },
        leadingContent = { Icon(icon, null) },
        colors = ListItemDefaults.colors(containerColor = androidx.compose.ui.graphics.Color.Transparent),
        modifier = Modifier.clip(MaterialTheme.shapes.medium).clickable(onClick = onClick),
    )
}

/** A full-screen folder picker that also shows hidden (dot-prefixed) folders. Back returns to the folder shown before. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FolderPickerDialog(storage: StorageManager, onPick: (File) -> Unit, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val fullAccess = storage.hasAllFilesAccess()
    val root = if (fullAccess) storage.externalRoot() else storage.downloadsDir()
    val folders = remember { mutableStateListOf(if (fullAccess) storage.downloadsDir() else root) }
    var showHidden by remember { mutableStateOf(true) }
    var newFolder by remember { mutableStateOf(false) }
    var refresh by remember { mutableIntStateOf(0) }

    fun open(folder: File) {
        if (folder != folders.last()) folders.add(folder)
    }
    fun openParent() {
        val parent = folders.last().parentFile ?: return
        if (folders.getOrNull(folders.lastIndex - 1) == parent) folders.removeAt(folders.lastIndex) else folders.add(parent)
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        BackPeek(onDismiss) {
        Pages(folders) { dir ->
        val children = remember(dir, showHidden, refresh) {
            (dir.listFiles()?.filter { it.isDirectory } ?: emptyList())
                .filter { showHidden || !it.name.startsWith(".") }
                .sortedWith(compareBy({ it.name.startsWith(".") }, { it.name.lowercase() }))
        }
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(stringResource(Res.string.picker_title)) },
                    navigationIcon = { IconButton(onClick = onDismiss) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(Res.string.action_back)) } },
                    actions = {
                        IconButton(onClick = { showHidden = !showHidden }) {
                            Icon(if (showHidden) Icons.Outlined.Visibility else Icons.Outlined.VisibilityOff, stringResource(Res.string.picker_show_hidden))
                        }
                        IconButton(onClick = { newFolder = true }) { Icon(Icons.Default.CreateNewFolder, stringResource(Res.string.picker_new_folder)) }
                    },
                )
            },
            bottomBar = {
                Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_cancel)) }
                    Spacer(Modifier.width(8.dp))
                    Button(onClick = { onPick(dir) }) { Text(stringResource(Res.string.picker_select_here)) }
                }
            },
        ) { padding ->
            Column(Modifier.padding(padding).fillMaxSize()) {
                if (!fullAccess && Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    Card(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
                    ) {
                        Column(Modifier.padding(16.dp)) {
                            Text(stringResource(Res.string.picker_limited), style = MaterialTheme.typography.bodyMedium)
                            TextButton(onClick = { storage.allFilesAccessIntent()?.let { runCatching { context.startActivity(it) } } }) {
                                Text(stringResource(Res.string.action_grant_all_files))
                            }
                        }
                    }
                }
                ListItem(
                    headlineContent = { Text(storage.describe(StorageKind.PATH, dir.absolutePath), maxLines = 2, overflow = TextOverflow.Ellipsis) },
                    leadingContent = {
                        IconButton(enabled = dir.absolutePath != root.absolutePath, onClick = ::openParent) {
                            Icon(Icons.Default.ArrowUpward, stringResource(Res.string.picker_up))
                        }
                    },
                )
                HorizontalDivider()
                if (children.isEmpty()) {
                    Text(
                        stringResource(Res.string.picker_empty),
                        Modifier.padding(24.dp),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                LazyColumn(Modifier.weight(1f)) {
                    items(children, key = { it.absolutePath }) { child ->
                        val hidden = child.name.startsWith(".")
                        ListItem(
                            headlineContent = { Text(child.name) },
                            supportingContent = if (hidden) ({ Text(stringResource(Res.string.picker_hidden_folder)) }) else null,
                            leadingContent = {
                                Icon(
                                    if (hidden) Icons.Outlined.FolderOff else Icons.Outlined.Folder, null,
                                    tint = if (hidden) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
                                )
                            },
                            modifier = Modifier.clickable { open(child) },
                        )
                    }
                }
            }
        }
        }
        }
    }

    if (newFolder) {
        var name by remember { mutableStateOf("") }
        var hidden by remember { mutableStateOf(false) }
        AlertDialog(
            onDismissRequest = { newFolder = false },
            title = { Text(stringResource(Res.string.picker_new_folder)) },
            text = {
                Column {
                    OutlinedTextField(name, { name = it }, label = { Text(stringResource(Res.string.picker_folder_name)) }, singleLine = true)
                    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(top = 8.dp).clickable { hidden = !hidden }) {
                        Checkbox(hidden, { hidden = it })
                        Column {
                            Text(stringResource(Res.string.picker_make_hidden))
                            Text(stringResource(Res.string.picker_make_hidden_desc), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(enabled = name.isNotBlank(), onClick = {
                    Folders.createFolder(folders.last(), name, hidden)?.let(::open)
                    refresh++
                    newFolder = false
                }) { Text(stringResource(Res.string.action_create)) }
            },
            dismissButton = { TextButton(onClick = { newFolder = false }) { Text(stringResource(Res.string.action_cancel)) } },
        )
    }
}
