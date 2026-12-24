package dev.saganak.ui

import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.Transition
import androidx.compose.animation.core.rememberTransition
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.remember

/** Whether the page is the open one; false while it is only seen behind the open one during a back gesture. */
val LocalPageOnTop = compositionLocalOf { true }

/** Runs [onBack] on back instead of closing the page. */
@Composable
fun BackHandler(enabled: Boolean, onBack: () -> Unit) =
    LocalPlatformUi.current.BackGesture(enabled = enabled, onProgress = {}, onCancel = {}, onBack = onBack)

/** A transition to [state]. A back gesture plays the one to [previous] with the finger, then [onBack] makes that the state. */
@Composable
fun <T : Any> rememberBackTransition(state: T, previous: T?, onBack: () -> Unit): Transition<T> {
    val seek = remember { SeekableTransitionState(state) }
    LaunchedEffect(state) { seek.animateTo(state) }
    LocalPlatformUi.current.BackGesture(
        enabled = previous != null,
        onProgress = { if (previous != null) seek.seekTo(it, previous) },
        onCancel = { seek.animateTo(state) },
        onBack = onBack,
    )
    return rememberTransition(seek)
}
