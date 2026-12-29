package dev.saganak.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.OpenInNew
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import dev.saganak.core.UpdateOffer
import dev.saganak.core.UpdateStage
import dev.saganak.core.ffi.FfiNoteBlock
import dev.saganak.core.ffi.FfiNoteKind
import dev.saganak.core.ffi.FfiNoteRun
import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.pluralStringResource
import org.jetbrains.compose.resources.stringResource

/** What is new in the offered Sağanak, and the buttons to take it. */
@Composable
fun UpdateDialog(offer: UpdateOffer, onUpdate: () -> Unit, onIgnore: () -> Unit, onClose: () -> Unit) {
    // Inside the dialog this is the size of its own window.
    val height = LocalWindowInfo.current.containerSize.height
    val list = key(offer.release.id) { rememberLazyListState() }
    val stage = offer.stage
    val asks = stage is UpdateStage.Failed || stage is UpdateStage.Allow
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val density = LocalDensity.current
        val low = with(density) { height.toDp() } / density.fontScale < 480.dp
        // The status scrolls with the notes there.
        LaunchedEffect(asks, low) { if (asks && low) list.scrollToItem(0) }
        Surface(
            Modifier.inset(20.dp, if (low) 12.dp else 48.dp).widthIn(max = 560.dp).fillMaxWidth().heightIn(max = 720.dp),
            shape = MaterialTheme.shapes.extraLarge,
            color = MaterialTheme.colorScheme.surfaceContainerHigh,
        ) {
            Column {
                if (!low) {
                    UpdateHead(offer)
                    HorizontalDivider()
                }
                LazyColumn(Modifier.weight(1f, fill = false), list) {
                    if (low) item {
                        UpdateHead(offer)
                        UpdateStatus(stage)
                    }
                    notes(offer)
                }
                HorizontalDivider()
                if (!low) UpdateStatus(stage)
                if (stage is UpdateStage.Downloading) {
                    LinearProgressIndicator(
                        progress = { stage.percent / 100f },
                        modifier = Modifier.fillMaxWidth().padding(start = 24.dp, top = 8.dp, end = 24.dp),
                    )
                }
                UpdateButtons(stage, onUpdate, onIgnore, onClose)
            }
        }
    }
}

/** Keeps clear of the window's edges but stays as small as what it holds, so a tap beside it still counts as outside. */
private fun Modifier.inset(horizontal: Dp, vertical: Dp) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.offset(-2 * horizontal.roundToPx(), -2 * vertical.roundToPx()))
    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
}

@Composable
private fun UpdateHead(offer: UpdateOffer) {
    val own = LocalPlatformUi.current.appVersion
    val uri = LocalUriHandler.current
    val changes = offer.changes ?: 0
    Row(Modifier.fillMaxWidth().padding(start = 24.dp, top = 16.dp, end = 12.dp, bottom = 12.dp)) {
        Column(Modifier.weight(1f).padding(top = 6.dp)) {
            Text(updateTitle(offer), Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall)
            Text(
                when {
                    offer.release.build != null && changes > 0 -> pluralStringResource(Res.plurals.update_changes, changes, changes)
                    offer.release.build != null -> stringResource(Res.string.update_have_build, own)
                    else -> stringResource(Res.string.update_have, own)
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        IconButton(onClick = { runCatching { uri.openUri(offer.release.page) } }) {
            Icon(Icons.AutoMirrored.Filled.OpenInNew, stringResource(Res.string.update_on_github), tint = MaterialTheme.colorScheme.primary)
        }
    }
}

@Composable
private fun UpdateStatus(stage: UpdateStage) {
    Text(
        when (stage) {
            UpdateStage.Idle -> stringResource(Res.string.update_hint)
            is UpdateStage.Downloading -> stringResource(Res.string.update_downloading_percent, stage.percent)
            is UpdateStage.Failed -> stage.message
            is UpdateStage.Allow -> stringResource(Res.string.update_allow_why)
            is UpdateStage.Ready -> stringResource(Res.string.update_ready)
        },
        // The bar tells how far the download is.
        Modifier.padding(start = 24.dp, top = 12.dp, end = 24.dp).semantics { if (stage !is UpdateStage.Downloading) liveRegion = LiveRegionMode.Polite },
        style = MaterialTheme.typography.bodySmall,
        color = if (stage is UpdateStage.Failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun UpdateButtons(stage: UpdateStage, onUpdate: () -> Unit, onIgnore: () -> Unit, onClose: () -> Unit) {
    FlowRow(
        Modifier.fillMaxWidth().padding(start = 20.dp, top = 10.dp, end = 20.dp, bottom = 14.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
    ) {
        if (stage is UpdateStage.Downloading) {
            TextButton(onClick = onClose) { Text(stringResource(Res.string.action_close)) }
        } else {
            TextButton(onClick = onIgnore) { Text(stringResource(Res.string.update_ignore)) }
            Button(onClick = onUpdate) { Text(stringResource(updateAction(stage))) }
        }
    }
}

private fun LazyListScope.notes(offer: UpdateOffer) {
    if (offer.notes.isEmpty()) item {
        val none = offer.release.build != null && offer.changes == 0
        Text(
            stringResource(if (none) Res.string.update_no_changes else Res.string.update_cant_show),
            Modifier.padding(horizontal = 24.dp, vertical = 16.dp),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    for (version in offer.notes) {
        if (offer.notes.size > 1) item { NoteTitle(version.version, MaterialTheme.typography.titleMedium) }
        items(version.blocks) { NoteLine(it) }
    }
    item { Spacer(Modifier.height(16.dp)) }
}

@Composable
private fun NoteTitle(text: String, style: TextStyle) = InEnglish {
    Text(text, Modifier.fillMaxWidth().padding(start = 24.dp, top = 16.dp, end = 24.dp, bottom = 4.dp).semantics { heading() }, style = style)
}

@Composable
private fun NoteLine(block: FfiNoteBlock) {
    if (block.kind == FfiNoteKind.HEADING) {
        NoteTitle(block.runs.joinToString("") { it.text }, MaterialTheme.typography.titleSmall)
        return
    }
    val linked = MaterialTheme.colorScheme.primary
    val text = remember(block, linked) { noteText(block.runs, linked) }
    val item = block.kind == FfiNoteKind.ITEM
    val depth = block.depth.toInt()
    // What belongs to an item but isn't its first line stands under its text.
    val indent = if (depth == 0) 0.dp else 16.dp * (depth - 1) + if (item) 0.dp else 14.dp
    InEnglish {
        Row(Modifier.fillMaxWidth().padding(start = 24.dp + indent, top = if (depth == 0) 12.dp else 4.dp, end = 24.dp)) {
            if (item) Text("•", Modifier.width(14.dp).clearAndSetSemantics {}, style = MaterialTheme.typography.bodyMedium)
            Text(text, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
        }
    }
}

/** The notes are in English, so they keep their direction in every language. */
@Composable
private fun InEnglish(content: @Composable () -> Unit) =
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr, content = content)

private fun noteText(runs: List<FfiNoteRun>, linked: Color): AnnotatedString = buildAnnotatedString {
    for (run in runs) {
        val style = SpanStyle(
            fontWeight = if (run.bold) FontWeight.SemiBold else null,
            fontStyle = if (run.italic) FontStyle.Italic else null,
            fontFamily = if (run.code) FontFamily.Monospace else null,
        )
        val url = run.link
        if (url == null) {
            withStyle(style) { append(run.text) }
        } else {
            val looks = TextLinkStyles(SpanStyle(color = linked, textDecoration = TextDecoration.Underline))
            withLink(LinkAnnotation.Url(url, looks)) { withStyle(style) { append(run.text) } }
        }
    }
}
