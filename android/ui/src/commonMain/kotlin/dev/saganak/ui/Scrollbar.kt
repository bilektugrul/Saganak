package dev.saganak.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** A draggable scrollbar for a list whose rows have the same height; tapping the track jumps there. */
@Composable
fun ListScrollbar(state: LazyListState, modifier: Modifier = Modifier) {
    val info = state.layoutInfo
    val total = info.totalItemsCount
    val first = info.visibleItemsInfo.firstOrNull() ?: return
    val itemSize = first.size + info.mainAxisItemSpacing
    val viewport = (info.viewportEndOffset - info.viewportStartOffset).toFloat()
    val content = (total * itemSize - info.mainAxisItemSpacing + info.beforeContentPadding + info.afterContentPadding).toFloat()
    if (itemSize <= 0 || content <= viewport) return
    val maxScroll = content - viewport
    val scrolled = state.firstVisibleItemIndex * itemSize + state.firstVisibleItemScrollOffset
    val scope = rememberCoroutineScope()
    val colors = MaterialTheme.colorScheme
    var dragging by remember { mutableStateOf(false) }
    val minThumb = with(LocalDensity.current) { 32.dp.toPx() }
    BoxWithConstraints(modifier.width(14.dp)) {
        val height = constraints.maxHeight.toFloat()
        val thumb = maxOf(height * viewport / content, minThumb).coerceAtMost(height)
        val top = (scrolled / maxScroll).coerceIn(0f, 1f) * (height - thumb)
        fun jump(y: Float) {
            val px = ((y - thumb / 2) / (height - thumb)).coerceIn(0f, 1f) * maxScroll
            scope.launch { state.scrollToItem((px / itemSize).toInt(), (px % itemSize).toInt()) }
        }
        Box(
            Modifier.fillMaxSize()
                .pointerInput(total, itemSize, height, viewport) { detectTapGestures { jump(it.y) } }
                .pointerInput(total, itemSize, height, viewport) {
                    detectVerticalDragGestures(
                        onDragStart = { dragging = true; jump(it.y) },
                        onDragEnd = { dragging = false },
                        onDragCancel = { dragging = false },
                    ) { change, _ ->
                        change.consume()
                        jump(change.position.y)
                    }
                },
        ) {
            Box(Modifier.align(Alignment.TopCenter).fillMaxHeight().width(4.dp).clip(CircleShape).background(colors.surfaceContainerHighest))
            Box(
                Modifier.align(Alignment.TopCenter)
                    .offset { IntOffset(0, top.roundToInt()) }
                    .width(if (dragging) 8.dp else 6.dp)
                    .height(with(LocalDensity.current) { thumb.toDp() })
                    .clip(CircleShape)
                    .background(colors.primary.copy(alpha = if (dragging) 1f else 0.7f)),
            )
        }
    }
}
