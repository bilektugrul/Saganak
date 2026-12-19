package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.PlaylistPlay
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuAnchorType
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuDefaults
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
import androidx.compose.ui.unit.dp
import dev.saganak.core.ListHeights
import dev.saganak.core.VideoPage
import dev.saganak.core.listFileName
import dev.saganak.resources.*
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ChoiceMenu(label: String, options: List<String>, selected: Int, onPick: (Int) -> Unit) {
    var open by remember { mutableStateOf(false) }
    ExposedDropdownMenuBox(expanded = open, onExpandedChange = { open = it }) {
        OutlinedTextField(
            value = options.getOrElse(selected) { "" },
            onValueChange = {},
            readOnly = true,
            label = { Text(label) },
            trailingIcon = { ExposedDropdownMenuDefaults.TrailingIcon(open) },
            modifier = Modifier.fillMaxWidth().menuAnchor(ExposedDropdownMenuAnchorType.PrimaryNotEditable),
        )
        ExposedDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEachIndexed { i, text ->
                DropdownMenuItem(text = { Text(text) }, onClick = { onPick(i); open = false })
            }
        }
    }
}

/** A video page read with yt-dlp: its title, the quality to fetch and the subtitles to put in. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun VideoCard(page: VideoPage, form: AddForm) {
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.primaryContainer, contentColor = colors.onPrimaryContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Outlined.Movie, null)
                Spacer(Modifier.width(10.dp))
                Text(page.title, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
            }
            val details = listOfNotNull(
                page.channel,
                durationText(page.durationSeconds).takeIf { page.durationSeconds > 0 },
                stringResource(Res.string.add_video_live).takeIf { page.live },
                pluralStringResource(Res.plurals.add_video_chapters, page.chapters, page.chapters).takeIf { page.chapters > 0 },
            )
            if (details.isNotEmpty()) Text(details.joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
        }
    }
    ChoiceMenu(stringResource(Res.string.add_video_quality), page.qualities.map { it.label }, form.videoPick) { i ->
        form.pickQuality(i)
    }
    val subtitles = form.visibleSubtitles()
    if (subtitles.isNotEmpty()) {
        Text(stringResource(Res.string.add_stream_subtitles), style = MaterialTheme.typography.labelLarge)
        FlowRow {
            for (sub in subtitles) {
                val auto = if (sub.automatic) " (" + stringResource(Res.string.add_video_automatic) + ")" else ""
                CheckRow(sub.name + auto, sub.language in form.videoSubs) { on ->
                    form.videoSubs = if (on) form.videoSubs + sub.language else form.videoSubs - sub.language
                }
            }
        }
    }
}

/** A playlist or channel: the videos to tick, which quality to take and how to name the files. */
@Composable
fun ListCard(page: VideoPage, form: AddForm) {
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.primaryContainer, contentColor = colors.onPrimaryContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.AutoMirrored.Outlined.PlaylistPlay, null)
                Spacer(Modifier.width(10.dp))
                Text(page.title.ifBlank { stringResource(Res.string.add_list_title) }, style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
            }
            val count = page.count.toInt()
            Text(
                listOfNotNull(page.channel, pluralStringResource(Res.plurals.add_list_videos, count, count)).joinToString(" · "),
                style = MaterialTheme.typography.bodyMedium,
            )
            Row(verticalAlignment = Alignment.CenterVertically) {
                val chosen = form.listChecked.size
                Text(pluralStringResource(Res.plurals.add_list_chosen, chosen, chosen), style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
                TextButton(onClick = { form.listChecked = page.entries.indices.filter { page.entries[it].available }.toSet() }) {
                    Text(stringResource(Res.string.add_list_all))
                }
                TextButton(onClick = { form.listChecked = emptySet() }) { Text(stringResource(Res.string.add_list_none)) }
            }
            Card(colors = CardDefaults.cardColors(containerColor = colors.surface, contentColor = colors.onSurface)) {
                LazyColumn(Modifier.fillMaxWidth().heightIn(max = 280.dp)) {
                    itemsIndexed(page.entries) { i, entry ->
                        val length = if (entry.durationSeconds > 0) " · " + durationText(entry.durationSeconds) else ""
                        CheckRow("${i + 1}. ${entry.title}$length", i in form.listChecked) { on ->
                            if (entry.available || !on) form.listChecked = if (on) form.listChecked + i else form.listChecked - i
                        }
                    }
                }
            }
            Text(stringResource(Res.string.add_list_desc), style = MaterialTheme.typography.bodySmall)
        }
    }
    val qualities = listOf(stringResource(Res.string.add_list_best)) + ListHeights.map { "${it}p" } +
        stringResource(Res.string.add_list_sound)
    ChoiceMenu(stringResource(Res.string.add_video_quality), qualities, form.listQuality) { form.listQuality = it }
    val example = form.listChecked.minOrNull()?.let { i -> listFileName(form.listTemplate, page, i, page.entries[i]) }
    OutlinedTextField(
        form.listTemplate, { form.listTemplate = it },
        label = { Text(stringResource(Res.string.add_list_names)) },
        supportingText = {
            Text(example?.let { stringResource(Res.string.add_list_example, it) } ?: stringResource(Res.string.add_list_names_hint))
        },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
}

/** A video page, but yt-dlp, which reads video pages, isn't on the device. */
@Composable
fun HelperCard(form: AddForm, onInstall: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.tertiaryContainer, contentColor = colors.onTertiaryContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(Res.string.add_ytdlp_needed), style = MaterialTheme.typography.titleSmall)
            Text(stringResource(Res.string.add_ytdlp_needed_desc), style = MaterialTheme.typography.bodySmall)
            form.ytdlpError?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.error) }
            if (form.installingYtdlp) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                    Spacer(Modifier.width(12.dp))
                    Text(stringResource(Res.string.ytdlp_installing), style = MaterialTheme.typography.bodyMedium)
                }
            } else {
                Button(onClick = onInstall) { Text(stringResource(Res.string.ytdlp_install)) }
            }
        }
    }
}
