package dev.saganak.ui

import androidx.activity.BackEventCompat
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.EnterExitState
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.Easing
import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.animateDp
import androidx.compose.animation.core.rememberTransition
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.ui.Modifier
import androidx.compose.ui.MotionDurationScale
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.rememberLifecycleOwner
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private const val SCALE = 0.9f
private const val SHIFT = 0.04f
private const val BACK_MILLIS = 220
private const val LEAVE_MILLIS = 75
private const val FADE_MILLIS = 150
private const val DARK_SHADE = 0.6f
private const val LIGHT_SHADE = 0.2f
private val Corner = 28.dp
private val BackEasing: Easing = CubicBezierEasing(0.1f, 0.1f, 0f, 1f)

private fun direction(swipeEdge: Int): Int = if (swipeEdge == BackEventCompat.EDGE_RIGHT) -1 else 1

/** False when animations are removed in the system settings. */
internal suspend fun motionOn(): Boolean = currentCoroutineContext()[MotionDurationScale]?.scaleFactor != 0f

private data class Page<T>(val depth: Int, val item: T) {
    val key get() = "$depth $item"
}

private fun <T> SnapshotStateList<T>.top() = Page(lastIndex, last())

private fun leaving(direction: Int): ExitTransition =
    scaleOut(tween(BACK_MILLIS, easing = BackEasing), SCALE) +
        slideOutHorizontally(tween(BACK_MILLIS, easing = BackEasing)) { (it * direction * SHIFT).roundToInt() } +
        fadeOut(tween(LEAVE_MILLIS, delayMillis = BACK_MILLIS - LEAVE_MILLIS))

/** The last page of [stack]; a back gesture shrinks it over the one before, which is composed only then. */
@Composable
internal fun <T : Any> Pages(stack: SnapshotStateList<T>, content: @Composable (T) -> Unit) {
    val top = stack.top()
    val scope = rememberCoroutineScope()
    val state = remember { SeekableTransitionState(top) }
    var swipe by remember { mutableStateOf<Int?>(null) }
    var undo by remember { mutableStateOf<Job?>(null) }
    val saved = rememberSaveableStateHolder()
    LaunchedEffect(Unit) {
        var before = emptySet<String>()
        snapshotFlow { stack.mapIndexed { i, item -> Page(i, item).key }.toSet() }.collect { open ->
            (before - open).forEach(saved::removeState)
            before = open
        }
    }
    LaunchedEffect(top) {
        undo?.cancel()
        state.animateTo(top)
        swipe = null
    }
    PredictiveBackHandler(stack.size > 1) { events ->
        val page = stack.top()
        val motion = motionOn()
        var started = false
        try {
            events.collect { event ->
                if (!motion || page.depth == 0 || stack.top() != page) return@collect
                if (!started) {
                    started = true
                    undo?.cancel()
                    state.snapTo(page)
                    swipe = direction(event.swipeEdge)
                }
                state.seekTo(event.progress.coerceIn(0f, 1f), Page(page.depth - 1, stack[page.depth - 1]))
            }
            if (page.depth > 0 && stack.top() == page) stack.removeAt(stack.lastIndex)
        } catch (cancelled: CancellationException) {
            undo?.cancel()
            undo = scope.launch {
                if (swipe == null || stack.top() != page) return@launch
                coroutineScope {
                    animate(state.fraction, 0f, animationSpec = tween((state.fraction * BACK_MILLIS).roundToInt())) { fraction, _ ->
                        launch { state.seekTo(fraction.coerceIn(0f, 1f)) }
                    }
                }
                state.snapTo(page)
                swipe = null
            }
            throw cancelled
        }
    }
    rememberTransition(state, "pages").AnimatedContent(
        transitionSpec = {
            val z = targetState.depth.toFloat()
            if (targetState.depth > initialState.depth) {
                ContentTransform(fadeIn(tween(FADE_MILLIS)), fadeOut(snap(FADE_MILLIS)), z, null)
            } else {
                ContentTransform(EnterTransition.None, swipe?.let(::leaving) ?: fadeOut(tween(FADE_MILLIS)), z, null)
            }
        },
    ) { page ->
        val onTop = stack.top() == page
        val corner by transition.animateDp({ tween(BACK_MILLIS, easing = BackEasing) }, label = "corner") {
            if (it == EnterExitState.PostExit && swipe != null) Corner else 0.dp
        }
        val lifecycle = rememberLifecycleOwner(if (onTop) Lifecycle.State.RESUMED else Lifecycle.State.CREATED)
        Box(Modifier.fillMaxSize().shade { corner / Corner }.corners { corner }) {
            CompositionLocalProvider(LocalLifecycleOwner provides lifecycle, LocalPageOnTop provides onTop) {
                saved.SaveableStateProvider(page.key) { content(page.item) }
            }
        }
    }
}

/** The content of a full-screen dialog; a back gesture shrinks it over what the dialog covers. */
@Composable
internal fun BackPeek(onBack: () -> Unit, content: @Composable () -> Unit) {
    val back by rememberUpdatedState(onBack)
    val scope = rememberCoroutineScope()
    val progress = remember { Animatable(0f) }
    val alpha = remember { Animatable(1f) }
    var direction by remember { mutableIntStateOf(1) }
    PredictiveBackHandler { events ->
        val motion = motionOn()
        try {
            events.collect {
                if (!motion) return@collect
                direction = direction(it.swipeEdge)
                progress.snapTo(BackEasing.transform(it.progress.coerceIn(0f, 1f)))
            }
            if (progress.value > 0f) alpha.animateTo(0f, tween(LEAVE_MILLIS))
            back()
        } catch (cancelled: CancellationException) {
            scope.launch {
                alpha.snapTo(1f)
                progress.animateTo(0f)
            }
            throw cancelled
        }
    }
    Box(
        Modifier.fillMaxSize().graphicsLayer {
            val scale = 1f - (1f - SCALE) * progress.value
            scaleX = scale
            scaleY = scale
            translationX = direction * SHIFT * size.width * progress.value
            this.alpha = alpha.value
        }.corners { Corner * progress.value },
    ) { content() }
}

@Composable
private fun Modifier.shade(progress: () -> Float): Modifier {
    val shade = if (MaterialTheme.colorScheme.background.luminance() < 0.5f) DARK_SHADE else LIGHT_SHADE
    return drawBehind {
        if (progress() > 0f) drawRect(Color.Black, Offset(-size.width, -size.height), size * 3f, alpha = shade * progress())
    }
}

private fun Modifier.corners(corner: () -> Dp): Modifier = graphicsLayer {
    shape = RoundedCornerShape(corner())
    clip = corner() > 0.dp
}
