package dev.saganak.core

import kotlinx.coroutines.flow.StateFlow

interface NetworkMonitor {

    data class State(val connected: Boolean, val unmetered: Boolean) {
        fun allows(wifiOnly: Boolean) = connected && (!wifiOnly || unmetered)
    }

    val state: StateFlow<State>
}
