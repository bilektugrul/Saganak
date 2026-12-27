package dev.saganak.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.intl.Locale
import androidx.compose.ui.unit.dp
import dev.saganak.core.ffi.FfiLanguage
import dev.saganak.core.ffi.languageOf
import dev.saganak.core.ffi.languages
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource

private const val GUIDE = "https://github.com/bilektugrul/Saganak/blob/master/TRANSLATING.md"

@Composable
internal fun LanguagePicker() {
    val platform = LocalPlatformUi.current
    var chosen by remember { mutableStateOf(platform.currentLanguage()) }
    var open by remember { mutableStateOf(false) }
    val offered = remember { languages() }
    val code = remember(chosen) { if (chosen.isEmpty()) "" else languageOf(chosen) }
    val name = offered.firstOrNull { it.tag == code }?.name ?: stringResource(Res.string.theme_system)
    NavRow(stringResource(Res.string.settings_language), name) { open = true }
    if (open) {
        LanguageDialog(offered, code, onDismiss = { open = false }) { tag ->
            open = false
            chosen = tag
            platform.setLanguage(tag)
        }
    }
}

/** Who translated the language the app is in, when they want to be named. */
@Composable
internal fun Translators() {
    val tag = Locale.current.toLanguageTag()
    val people = remember(tag) { languageOf(tag).let { code -> languages().firstOrNull { it.tag == code } }?.translators.orEmpty() }
    if (people.isEmpty()) return
    Text(
        stringResource(Res.string.about_translators, people.joinToString(", ")),
        Modifier.padding(vertical = 8.dp),
        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@Composable
private fun LanguageDialog(offered: List<FfiLanguage>, selected: String, onDismiss: () -> Unit, onPick: (String) -> Unit) {
    val uri = LocalUriHandler.current
    var typed by remember { mutableStateOf("") }
    val words = foldForSearch(typed.trim())
    val shown = offered.filter { l -> listOf(l.name, l.english, l.tag).any { words in foldForSearch(it) } }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.language_choose)) },
        text = {
            Column {
                OutlinedTextField(
                    typed, { typed = it },
                    label = { Text(stringResource(Res.string.language_search)) },
                    singleLine = true, modifier = Modifier.fillMaxWidth(),
                )
                LazyColumn(Modifier.weight(1f, fill = false).padding(vertical = 8.dp)) {
                    if (words.isEmpty()) {
                        item { LanguageRow(stringResource(Res.string.theme_system), "", selected.isEmpty()) { onPick("") } }
                    } else if (shown.isEmpty()) {
                        item { Text(stringResource(Res.string.language_none), Modifier.padding(vertical = 12.dp)) }
                    }
                    items(shown, key = { it.tag }) { l -> LanguageRow(l.name, note(l), l.tag == selected) { onPick(l.tag) } }
                }
                Text(
                    stringResource(Res.string.language_note),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        dismissButton = { TextButton(onClick = { uri.openUri(GUIDE) }) { Text(stringResource(Res.string.language_help)) } },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.action_close)) } },
    )
}

@Composable
private fun note(l: FfiLanguage): String {
    val share = l.share.toInt()
    val state = when {
        l.complete -> return if (l.english == l.name) "" else l.english
        l.machine -> stringResource(Res.string.language_machine, share)
        else -> stringResource(Res.string.language_share, share)
    }
    return "${l.english} · $state"
}

@Composable
private fun LanguageRow(name: String, note: String, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(MaterialTheme.shapes.small).clickable(onClick = onClick).heightIn(min = 48.dp).padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(name, style = MaterialTheme.typography.bodyLarge)
            if (note.isNotEmpty()) Text(note, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        if (selected) Icon(Icons.Filled.Check, null, tint = MaterialTheme.colorScheme.primary)
    }
}
