package dev.saganak.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.FilterChip
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import dev.saganak.core.ffi.matchTorrentFiles
import dev.saganak.core.ffi.torrentSearchWithType
import dev.saganak.engine.FileCategory
import dev.saganak.resources.*
import dev.saganak.resources.Res
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.jetbrains.compose.resources.stringResource

/** The positions of the files [search] fits, in order. */
@Composable
internal fun rememberMatching(paths: List<String>, sizes: List<ULong>, search: String): List<Int> {
    val all = remember(paths.size) { paths.indices.toList() }
    val found by produceState(all, paths, sizes, search) {
        value = if (search.isBlank()) all else withContext(Dispatchers.Default) { matchTorrentFiles(paths, sizes, search).map { it.toInt() } }
    }
    // A shorter list comes before what fits in it.
    return remember(found, paths.size) { found.filter { it < paths.size } }
}

@Composable
internal fun FileSearchField(search: String, modifier: Modifier = Modifier, onSearch: (String) -> Unit) {
    Column(modifier.fillMaxWidth()) {
        OutlinedTextField(
            search, onSearch,
            label = { Text(stringResource(Res.string.torrent_search_files)) },
            placeholder = { Text(stringResource(Res.string.torrent_search_hint)) },
            singleLine = true, modifier = Modifier.fillMaxWidth(),
        )
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((category, title) in CATEGORIES.filter { it.first != FileCategory.APP } + (FileCategory.OTHER to Res.string.torrent_type_other)) {
                val kind = category.name.lowercase()
                val on = search.split(' ').contains("type:$kind")
                FilterChip(selected = on, onClick = { onSearch(torrentSearchWithType(search, if (on) "" else kind)) }, label = { Text(stringResource(title)) })
            }
        }
    }
}
