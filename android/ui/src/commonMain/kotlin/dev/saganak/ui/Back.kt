package dev.saganak.ui

import androidx.compose.runtime.compositionLocalOf

/** Whether the page is the open one; false while it is only seen behind the open one during a back gesture. */
val LocalPageOnTop = compositionLocalOf { true }
