package dev.saganak.core

import dev.saganak.data.NetType
import dev.saganak.data.NetColumn
import kotlinx.coroutines.flow.StateFlow

interface NetworkMonitor {

    /** [type]: null if unknown (e.g. VPN, or the system doesn't report it); then the type rule isn't applied. */
    data class State(val connected: Boolean, val unmetered: Boolean, val type: NetType? = null) {
        /** The columns of the network rules that fit it, connected or not. */
        val columns: List<NetColumn> get() = NetColumn.entries.filter { if (it == NetColumn.METERED) !unmetered else it.type != null && it.type == type }
    }

    val state: StateFlow<State>
}
