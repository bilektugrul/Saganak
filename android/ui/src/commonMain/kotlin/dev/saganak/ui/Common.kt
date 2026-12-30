package dev.saganak.ui

import dev.saganak.resources.*
import dev.saganak.resources.Res
import org.jetbrains.compose.resources.stringResource
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.outlined.Android
import androidx.compose.material.icons.outlined.Archive
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.isSecondaryPressed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.dp
import dev.saganak.core.DownloadController
import dev.saganak.core.LiveStats
import dev.saganak.core.errorText
import dev.saganak.data.DownloadItem
import dev.saganak.data.DownloadStatus
import dev.saganak.engine.FileCategory
import dev.saganak.engine.Format
import dev.saganak.engine.ResumeSupport
import dev.saganak.engine.SegmentState
import dev.saganak.ui.theme.LocalSettings

fun categoryIcon(category: FileCategory): ImageVector = when (category) {
    FileCategory.VIDEO -> Icons.Outlined.Movie
    FileCategory.MUSIC -> Icons.Outlined.MusicNote
    FileCategory.DOCUMENT -> Icons.Outlined.Description
    FileCategory.ARCHIVE -> Icons.Outlined.Archive
    FileCategory.APP -> Icons.Outlined.Android
    FileCategory.IMAGE -> Icons.Outlined.Image
    FileCategory.OTHER -> Icons.AutoMirrored.Outlined.InsertDriveFile
}

@Composable
fun categoryLabel(category: FileCategory?): String = stringResource(
    when (category) {
        null -> Res.string.filter_all
        FileCategory.VIDEO -> Res.string.cat_video
        FileCategory.MUSIC -> Res.string.cat_music
        FileCategory.DOCUMENT -> Res.string.cat_document
        FileCategory.ARCHIVE -> Res.string.cat_archive
        FileCategory.APP -> Res.string.cat_app
        FileCategory.IMAGE -> Res.string.cat_image
        FileCategory.OTHER -> Res.string.cat_other
    }
)

@Composable
fun statusLabel(item: DownloadItem): String =
    if (item.waitsForDevice) stringResource(Res.string.status_waiting_device) else statusLabel(item.status)

/** The state of a download, with the device a file from one comes from. */
@Composable
fun receivedLabel(item: DownloadItem, sender: String?): String {
    if (sender == null) return statusLabel(item)
    val state = when (item.status) {
        DownloadStatus.DOWNLOADING -> stringResource(Res.string.receive_running)
        DownloadStatus.COMPLETED -> stringResource(Res.string.receive_done)
        else -> statusLabel(item)
    }
    return "$state · $sender"
}

@Composable
fun failureLabel(item: DownloadItem): String = item.offerEnded ?: stringResource(errorText(item.errorKind))

/** The name of the paired device that gives the file; null when a server does. */
@Composable
fun senderName(controller: DownloadController, item: DownloadItem): String? {
    val id = item.fromDevice ?: return null
    val devices by controller.devices.collectAsState()
    return devices.firstOrNull { it.id == id }?.name ?: stringResource(Res.string.device_unknown)
}

@Composable
fun statusLabel(status: DownloadStatus): String = stringResource(
    when (status) {
        DownloadStatus.QUEUED -> Res.string.status_queued
        DownloadStatus.SCHEDULED -> Res.string.status_scheduled
        DownloadStatus.CONNECTING -> Res.string.status_connecting
        DownloadStatus.DOWNLOADING -> Res.string.status_downloading
        DownloadStatus.WAITING_NETWORK -> Res.string.status_waiting_network
        DownloadStatus.VERIFYING -> Res.string.status_verifying
        DownloadStatus.MERGING -> Res.string.status_merging
        DownloadStatus.PAUSED -> Res.string.status_paused
        DownloadStatus.COMPLETED -> Res.string.status_completed
        DownloadStatus.FAILED -> Res.string.status_failed
        DownloadStatus.REVIEW -> Res.string.status_review
        DownloadStatus.METADATA -> Res.string.status_metadata
        DownloadStatus.CHECKING -> Res.string.status_checking
        DownloadStatus.SEEDING -> Res.string.status_seeding
        DownloadStatus.MOVING -> Res.string.status_moving
    }
)

@Composable
fun speedText(bytesPerSecond: Long): String = Format.speed(bytesPerSecond, LocalSettings.current.speedInBits)

@Composable
fun durationText(seconds: Long): String = Format.duration(
    seconds, stringResource(Res.string.unit_hour), stringResource(Res.string.unit_minute), stringResource(Res.string.unit_second),
)

/** Why a multi-connection download isn't possible; null if it is. */
enum class SingleReason { NO_RANGE, UNKNOWN_SIZE, ENCODED }

fun singleConnectionReason(resume: ResumeSupport, total: Long, encoding: String? = null): SingleReason? = when {
    resume != ResumeSupport.SUPPORTED -> SingleReason.NO_RANGE
    total <= 0 -> SingleReason.UNKNOWN_SIZE
    !encoding.isNullOrEmpty() -> SingleReason.ENCODED
    else -> null
}

fun DownloadItem.singleReason(): SingleReason? = if (!probed) null else singleConnectionReason(resumeSupport, totalBytes)

@Composable
fun singleReasonText(reason: SingleReason): String = stringResource(
    when (reason) {
        SingleReason.NO_RANGE -> Res.string.single_no_range
        SingleReason.UNKNOWN_SIZE -> Res.string.single_unknown_size
        SingleReason.ENCODED -> Res.string.single_encoded
    }
)

/** Combines the persistent record with live statistics. */
fun downloadedOf(item: DownloadItem, live: LiveStats?) = live?.downloaded ?: item.downloadedBytes

fun activeOf(item: DownloadItem, live: LiveStats?) = live?.activeMs ?: item.activeMs
fun totalOf(item: DownloadItem, live: LiveStats?) = live?.total?.takeIf { it > 0 } ?: item.totalBytes

/** A horizontal map showing the range each connection downloads. */
@Composable
fun SegmentMap(
    segments: List<SegmentState>,
    total: Long,
    modifier: Modifier = Modifier,
    done: Boolean = false,
) {
    val primary = MaterialTheme.colorScheme.primary
    val track = MaterialTheme.colorScheme.surfaceContainerHighest
    val edge = MaterialTheme.colorScheme.tertiary
    Canvas(modifier) {
        val w = size.width
        val h = size.height
        val r = CornerRadius(h / 2, h / 2)
        drawRoundRect(track, cornerRadius = r)
        if (done) {
            drawRoundRect(primary, cornerRadius = r)
            return@Canvas
        }
        if (total <= 0) return@Canvas
        for (s in segments) {
            val x0 = s.start.toFloat() / total * w
            val x1 = (s.position.coerceAtMost(total)).toFloat() / total * w
            if (x1 > x0) drawRect(primary, Offset(x0, 0f), Size(x1 - x0, h))
            if (!s.done && s.end >= 0) {
                drawLine(edge, Offset(x1, 0f), Offset(x1, h), strokeWidth = 2.dp.toPx())
            }
        }
    }
}

/** A line chart of the latest speed samples. */
@Composable
fun SpeedGraph(history: List<Long>, modifier: Modifier = Modifier) {
    val line = MaterialTheme.colorScheme.primary
    Canvas(modifier) {
        if (history.size < 2) return@Canvas
        val max = (history.max().coerceAtLeast(1)).toFloat()
        val step = size.width / (DownloadController.HISTORY - 1)
        val offset = size.width - step * (history.size - 1)
        val path = Path()
        history.forEachIndexed { i, v ->
            val x = offset + i * step
            val y = size.height - v / max * size.height * 0.92f
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        val fill = Path().apply {
            addPath(path)
            lineTo(size.width, size.height)
            lineTo(offset, size.height)
            close()
        }
        drawPath(fill, Brush.verticalGradient(listOf(line.copy(alpha = 0.35f), Color.Transparent)))
        drawPath(path, line, style = Stroke(width = 2.dp.toPx(), cap = StrokeCap.Round))
    }
}

@Composable
fun Pill(text: String, container: Color, content: Color, icon: ImageVector? = null) {
    Surface(color = container, contentColor = content, shape = MaterialTheme.shapes.small) {
        Row(Modifier.padding(horizontal = 8.dp, vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
            if (icon != null) Icon(icon, null, Modifier.size(14.dp).padding(end = 4.dp))
            Text(text, style = MaterialTheme.typography.labelSmall)
        }
    }
}

private val HTTP_CODE = Regex("""HTTP (\d{3})""")

fun httpCodeOf(message: String?): Int? = message?.let { HTTP_CODE.find(it)?.groupValues?.get(1)?.toIntOrNull() }

/** A user-facing explanation of the HTTP error code. */
@Composable
fun httpExplanation(code: Int): String = when (code) {
    400 -> stringResource(Res.string.http_400)
    401 -> stringResource(Res.string.http_401)
    403 -> stringResource(Res.string.http_403)
    404 -> stringResource(Res.string.http_404)
    410 -> stringResource(Res.string.http_410)
    416 -> stringResource(Res.string.http_416)
    429 -> stringResource(Res.string.http_429)
    503 -> stringResource(Res.string.http_503)
    in 500..599 -> stringResource(Res.string.http_5xx, code)
    else -> stringResource(Res.string.http_other, code)
}

/** Right mouse click; the desktop counterpart of a long press. Must come before the click handler. */
fun Modifier.onSecondaryClick(action: () -> Unit): Modifier = onSecondaryClickAt { action() }

/** Right click; gives the clicked point (relative to the element), where the context menu opens. */
fun Modifier.onSecondaryClickAt(action: (Offset) -> Unit): Modifier = pointerInput(action) {
    awaitPointerEventScope {
        while (true) {
            val event = awaitPointerEvent(PointerEventPass.Initial)
            if (event.type == PointerEventType.Press && event.buttons.isSecondaryPressed) {
                event.changes.forEach { it.consume() }
                action(event.changes.first().position)
            }
        }
    }
}
