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
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.outlined.PlaylistPlay
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.TriStateCheckbox
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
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
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.saganak.core.ListHeights
import dev.saganak.core.VideoPage
import dev.saganak.core.YtdlpInstall
import dev.saganak.engine.Format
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

/** A playlist or channel, read entry by entry: the videos in pages of 50 to tick, which quality to take and how to name the files. */
@Composable
fun ListCard(form: AddForm) {
    val colors = MaterialTheme.colorScheme
    val picker = form.list ?: return
    val view = form.listView
    Card(colors = CardDefaults.cardColors(containerColor = colors.primaryContainer, contentColor = colors.onPrimaryContainer)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.AutoMirrored.Outlined.PlaylistPlay, null)
                Spacer(Modifier.width(10.dp))
                Text(
                    view?.title?.ifBlank { null } ?: stringResource(Res.string.add_list_title),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
            }
            if (view == null) {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                return@Column
            }
            val loaded = view.loaded.toInt()
            val total = view.count?.toInt() ?: loaded
            val countText = pluralStringResource(Res.plurals.add_list_videos, total, total) +
                if (view.count == null && (view.more || view.reading)) "+" else ""
            Text(listOfNotNull(view.channel, countText).joinToString(" · "), style = MaterialTheme.typography.bodyMedium)
            OutlinedTextField(
                form.listFilter,
                {
                    form.listFilter = it
                    form.listView = picker.setFilter(it)
                },
                label = { Text(stringResource(Res.string.add_list_search)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            FlowRow(verticalArrangement = Arrangement.Center) {
                Row(
                    Modifier.toggleable(view.pageCheck == 2.toUByte(), role = Role.Checkbox) {
                        form.listView = picker.setPageChecked(view.pageCheck != 2.toUByte())
                    }.padding(end = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TriStateCheckbox(
                        when (view.pageCheck.toInt()) {
                            2 -> ToggleableState.On
                            1 -> ToggleableState.Indeterminate
                            else -> ToggleableState.Off
                        },
                        null,
                    )
                    Text(stringResource(Res.string.add_list_this_page), style = MaterialTheme.typography.bodyMedium)
                }
                TextButton(onClick = { form.listView = picker.setAll(true) }) {
                    Text(
                        when {
                            view.filtering -> stringResource(Res.string.add_list_all_matches, view.shown.toInt())
                            view.reading || view.more -> stringResource(Res.string.add_list_all_loaded, loaded)
                            else -> stringResource(Res.string.add_list_all)
                        },
                    )
                }
                TextButton(onClick = { form.listView = picker.setAll(false) }) { Text(stringResource(Res.string.add_list_none)) }
            }
            val hidden = view.hideUnavailable
            Row(
                Modifier.toggleable(hidden, role = Role.Checkbox) { form.listView = picker.setHideUnavailable(it) },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Checkbox(hidden, null)
                Text(stringResource(Res.string.add_list_hide), style = MaterialTheme.typography.bodyMedium)
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    form.listRange,
                    { form.listRange = it },
                    label = { Text(stringResource(Res.string.add_list_range)) },
                    placeholder = { Text("1-20, 45, 60-") },
                    isError = form.listRangeError != null,
                    supportingText = form.listRangeError?.let { { Text(it) } },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                TextButton(onClick = {
                    form.listRangeError = picker.selectRange(form.listRange)
                    form.listView = picker.view()
                }) { Text(stringResource(Res.string.add_list_range_pick)) }
            }
            Card(colors = CardDefaults.cardColors(containerColor = colors.surface, contentColor = colors.onSurface)) {
                Column(Modifier.fillMaxWidth()) {
                    if (view.rows.isEmpty()) {
                        Text(
                            stringResource(if (view.reading) Res.string.add_list_reading_start else Res.string.add_list_empty),
                            Modifier.padding(16.dp),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                    val unavailable = stringResource(Res.string.add_list_unavailable)
                    view.rows.forEach { row ->
                        val length = if (row.duration > 0) durationText(row.duration) else ""
                        Row(
                            Modifier.fillMaxWidth()
                                .toggleable(row.checked, enabled = row.available, role = Role.Checkbox) {
                                    form.listView = picker.toggle(row.index, it)
                                }
                                .semantics {
                                    contentDescription = listOfNotNull(
                                        "${row.number}. ${row.title}", length.ifBlank { null }, unavailable.takeIf { !row.available },
                                    ).joinToString(", ")
                                }
                                .padding(end = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(row.checked, null, enabled = row.available)
                            Text(
                                "${row.number}. ${row.title}",
                                Modifier.weight(1f),
                                style = MaterialTheme.typography.bodyMedium,
                                color = if (row.available) colors.onSurface else colors.onSurface.copy(alpha = 0.38f),
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (length.isNotEmpty()) {
                                Spacer(Modifier.width(8.dp))
                                Text(length, style = MaterialTheme.typography.bodySmall, color = colors.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
            if (view.pages > 1u) {
                FlowRow(verticalArrangement = Arrangement.Center) {
                    IconButton(onClick = { form.listView = picker.go(view.page - 1u) }, enabled = view.page > 0u) {
                        Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, stringResource(Res.string.add_list_previous))
                    }
                    view.nav.forEach { n ->
                        if (n < 0) {
                            Text("…", Modifier.padding(horizontal = 4.dp))
                        } else {
                            val current = n.toUInt() == view.page
                            val label = stringResource(Res.string.add_list_page, n + 1)
                            TextButton(
                                onClick = { form.listView = picker.go(n.toUInt()) },
                                modifier = Modifier.semantics { contentDescription = label; selected = current },
                                colors = if (current) ButtonDefaults.textButtonColors(containerColor = colors.primary, contentColor = colors.onPrimary)
                                else ButtonDefaults.textButtonColors(contentColor = colors.onPrimaryContainer),
                            ) { Text("${n + 1}") }
                        }
                    }
                    IconButton(onClick = { form.listView = picker.go(view.page + 1u) }, enabled = view.page + 1u < view.pages) {
                        Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, stringResource(Res.string.add_list_next))
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (view.shown > 0u) {
                    val of = if (view.filtering) stringResource(Res.string.add_list_matches, view.shown.toInt())
                    else pluralStringResource(Res.plurals.add_list_videos, view.shown.toInt(), view.shown.toInt()) +
                        if (view.more || view.reading) "+" else ""
                    Text(
                        stringResource(Res.string.add_list_span, view.spanFrom.toInt(), view.spanTo.toInt(), of),
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.weight(1f),
                    )
                } else {
                    Spacer(Modifier.weight(1f))
                }
                val chosen = view.checked.toInt()
                Text(
                    if (view.checkedPages > 1u) stringResource(Res.string.add_list_chosen_pages, chosen, view.checkedPages.toInt())
                    else pluralStringResource(Res.plurals.add_list_chosen, chosen, chosen),
                    style = MaterialTheme.typography.labelLarge,
                )
            }
            if (view.reading) {
                LinearProgressIndicator(Modifier.fillMaxWidth())
                Text(stringResource(Res.string.add_list_reading, loaded), style = MaterialTheme.typography.bodySmall)
            } else if (view.more) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(Res.string.add_list_more, loaded), style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                    TextButton(onClick = { picker.loadMore() }) { Text(stringResource(Res.string.add_list_load_more)) }
                }
            }
            view.error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = colors.error) }
            Text(stringResource(Res.string.add_list_desc), style = MaterialTheme.typography.bodySmall)
        }
    }
    val qualities = listOf(stringResource(Res.string.add_list_best)) + ListHeights.map { "${it}p" } +
        stringResource(Res.string.add_list_sound)
    ChoiceMenu(stringResource(Res.string.add_video_quality), qualities, form.listQuality) { form.listQuality = it }
    val example = remember(form.listTemplate, view?.revision) { picker.preview(form.listTemplate).ifBlank { null } }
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

/** A video page, but yt-dlp, which reads video pages, isn't on the device: asks before it is installed. */
@Composable
fun HelperCard(form: AddForm, install: YtdlpInstall, onInstall: () -> Unit, onCancel: () -> Unit, onSkip: () -> Unit) {
    val colors = MaterialTheme.colorScheme
    Card(colors = CardDefaults.cardColors(containerColor = colors.tertiaryContainer, contentColor = colors.onTertiaryContainer)) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(stringResource(Res.string.add_ytdlp_needed), style = MaterialTheme.typography.titleSmall)
            if (!form.ytdlpSupported) {
                Text(stringResource(Res.string.ytdlp_unsupported), style = MaterialTheme.typography.bodySmall)
                TextButton(onClick = onSkip) { Text(stringResource(Res.string.add_ytdlp_not_now)) }
                return@Column
            }
            if (install is YtdlpInstall.Running) {
                YtdlpProgress(install, onCancel)
                return@Column
            }
            Text(stringResource(Res.string.add_ytdlp_needed_desc), style = MaterialTheme.typography.bodySmall)
            if (form.ytdlpMetered) Text(stringResource(Res.string.add_ytdlp_metered), style = MaterialTheme.typography.bodySmall)
            val failed = install as? YtdlpInstall.Failed
            failed?.let { Text(it.message, style = MaterialTheme.typography.bodySmall, color = colors.error) }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(onClick = onInstall) {
                    Text(stringResource(if (failed == null) Res.string.ytdlp_install else Res.string.action_retry))
                }
                TextButton(onClick = onSkip) { Text(stringResource(Res.string.add_ytdlp_not_now)) }
            }
        }
    }
}

/** How far installing yt-dlp is; it can't be cancelled once the file is in. */
@Composable
fun YtdlpProgress(install: YtdlpInstall.Running, onCancel: () -> Unit) {
    if (install.total > 0 && !install.preparing) {
        LinearProgressIndicator({ install.done.toFloat() / install.total }, Modifier.fillMaxWidth())
    } else {
        LinearProgressIndicator(Modifier.fillMaxWidth())
    }
    Text(
        if (install.preparing) stringResource(Res.string.ytdlp_preparing)
        else stringResource(
            Res.string.ytdlp_downloading,
            Format.bytes(install.done),
            if (install.total > 0) Format.bytes(install.total) else "?",
        ),
        style = MaterialTheme.typography.bodyMedium,
        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
    )
    if (!install.preparing) TextButton(onClick = onCancel) { Text(stringResource(Res.string.action_cancel)) }
}

/** Under a video page's own result, when the user didn't want yt-dlp for it. */
@Composable
fun YtdlpSkippedNote(onInstall: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Text(
            stringResource(Res.string.add_ytdlp_skipped),
            Modifier.weight(1f),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        TextButton(onClick = onInstall) { Text(stringResource(Res.string.ytdlp_install)) }
    }
}
