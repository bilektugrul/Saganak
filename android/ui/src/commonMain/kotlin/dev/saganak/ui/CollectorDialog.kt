package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.saganak.data.PageLink
import dev.saganak.engine.FileCategory
import dev.saganak.engine.RequestOptions
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.launch
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

internal val CATEGORIES = listOf(
    FileCategory.VIDEO to Res.string.collector_video,
    FileCategory.MUSIC to Res.string.collector_music,
    FileCategory.DOCUMENT to Res.string.collector_documents,
    FileCategory.ARCHIVE to Res.string.collector_archives,
    FileCategory.APP to Res.string.collector_apps,
    FileCategory.IMAGE to Res.string.collector_images,
)

/** Lists every file a page links to; the picked ones open in the add sheet together. */
@Composable
fun CollectorDialog(vm: MainViewModel, start: String, onDismiss: () -> Unit) {
    val scope = rememberCoroutineScope()
    var page by remember { mutableStateOf(start) }
    var links by remember { mutableStateOf<List<PageLink>?>(null) }
    var picked by remember { mutableStateOf(emptySet<String>()) }
    var category by remember { mutableStateOf<FileCategory?>(null) }
    var filter by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    fun search() {
        if (page.isBlank()) return
        loading = true
        error = null
        scope.launch {
            try {
                links = vm.collectLinks(page.trim())
                picked = emptySet()
            } catch (e: Exception) {
                error = e.message
            }
            loading = false
        }
    }
    val shown = links.orEmpty().filter { l ->
        (category == null || l.category == category) &&
            (filter.isBlank() || l.name.contains(filter.trim(), true) || l.text?.contains(filter.trim(), true) == true)
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(Res.string.collector_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = page,
                    onValueChange = { page = it },
                    label = { Text(stringResource(Res.string.collector_page)) },
                    singleLine = true,
                    trailingIcon = { IconButton(onClick = ::search) { Icon(Icons.Default.Search, null) } },
                    modifier = Modifier.fillMaxWidth(),
                )
                when {
                    loading -> CircularProgressIndicator(Modifier.size(24.dp))
                    error != null -> Text(error.orEmpty(), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                    links?.isEmpty() == true -> Text(stringResource(Res.string.collector_none), style = MaterialTheme.typography.bodySmall)
                    links != null -> {
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            item { FilterChip(category == null, { category = null }, { Text(stringResource(Res.string.collector_all)) }) }
                            items(CATEGORIES) { (c, label) ->
                                val n = links.orEmpty().count { it.category == c }
                                FilterChip(category == c, { category = c }, { Text("${stringResource(label)} $n") })
                            }
                        }
                        OutlinedTextField(
                            value = filter,
                            onValueChange = { filter = it },
                            label = { Text(stringResource(Res.string.collector_filter)) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                stringResource(Res.string.collector_found, links.orEmpty().size, shown.size, picked.size),
                                style = MaterialTheme.typography.bodySmall,
                                modifier = Modifier.weight(1f),
                            )
                            TextButton(onClick = { picked = picked + shown.map { it.url } }) { Text(stringResource(Res.string.collector_all)) }
                            TextButton(onClick = { picked = picked - shown.map { it.url }.toSet() }) { Text(stringResource(Res.string.add_zip_none)) }
                        }
                        LazyColumn(Modifier.heightIn(max = 320.dp)) {
                            itemsIndexed(shown) { _, link ->
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Checkbox(link.url in picked, { on -> picked = if (on) picked + link.url else picked - link.url })
                                    Column {
                                        Text(link.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1)
                                        Text(
                                            listOfNotNull(link.text, link.url.substringAfter("://").substringBefore('/')).joinToString(" · "),
                                            style = MaterialTheme.typography.bodySmall,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        },
        confirmButton = {
            TextButton(
                enabled = picked.isNotEmpty(),
                onClick = {
                    val chosen = links.orEmpty().filter { it.url in picked }.joinToString("\n") { it.url }
                    vm.addRequest.value = AddRequest(text = chosen, options = RequestOptions(referer = page.trim()))
                    onDismiss()
                },
            ) { Text(pluralStringResource(Res.plurals.collector_add, picked.size, picked.size)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(Res.string.collector_close)) } },
    )
}
