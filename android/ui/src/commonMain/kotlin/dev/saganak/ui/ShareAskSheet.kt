package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Card
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.StringResource
import org.jetbrains.compose.resources.stringResource

private const val NAMES = 3

/** Asked when torrents finish and the user hasn't said yet whether to share them. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ShareAskSheet(vm: MainViewModel, ids: Set<Long>) {
    val all by vm.all.collectAsStateWithLifecycle()
    var remember by rememberSaveable { mutableStateOf(false) }
    val names = all.filter { it.id in ids }.take(NAMES).map { it.fileName }

    @Composable
    fun answer(title: StringResource, detail: StringResource, value: String) {
        Card(onClick = { vm.answerShare(value, remember) }, modifier = Modifier.fillMaxWidth()) {
            Column(Modifier.padding(16.dp)) {
                Text(stringResource(title), style = MaterialTheme.typography.titleSmall)
                Text(
                    stringResource(detail),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }

    ModalBottomSheet(onDismissRequest = vm::postponeShare, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
        Column(
            Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                if (ids.size == 1) stringResource(Res.string.torrent_share_ask_title)
                else stringResource(Res.string.torrent_share_ask_title_many, ids.size),
                style = MaterialTheme.typography.titleLarge,
            )
            Column {
                names.forEach { Text(it, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                if (ids.size > names.size) {
                    Text(
                        stringResource(Res.string.torrent_share_ask_more, ids.size - names.size),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            Text(
                stringResource(Res.string.torrent_share_ask_text),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            answer(Res.string.torrent_share_ask_limits, Res.string.torrent_share_ask_limits_text, "LIMITS")
            answer(Res.string.torrent_share_ask_always, Res.string.torrent_share_ask_always_text, "ALWAYS")
            answer(Res.string.torrent_share_ask_never, Res.string.torrent_share_ask_never_text, "NEVER")
            Row(verticalAlignment = Alignment.CenterVertically) {
                CheckRow(stringResource(Res.string.torrent_share_ask_remember), remember) { remember = it }
                Spacer(Modifier.weight(1f))
                TextButton(onClick = vm::postponeShare) { Text(stringResource(Res.string.torrent_share_ask_later)) }
            }
        }
    }
}
