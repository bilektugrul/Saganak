package dev.saganak.core

import dev.saganak.data.NetType
import dev.saganak.data.NetworkRule
import dev.saganak.resources.Res
import dev.saganak.resources.net_cellular
import dev.saganak.resources.net_wifi
import dev.saganak.resources.net_wired
import kotlinx.coroutines.flow.StateFlow
import org.jetbrains.compose.resources.StringResource

fun netTypeLabel(type: NetType): StringResource = when (type) {
    NetType.WIRED -> Res.string.net_wired
    NetType.WIFI -> Res.string.net_wifi
    NetType.CELLULAR -> Res.string.net_cellular
}

interface NetworkMonitor {

    /** [type]: null if unknown (e.g. VPN, or the system doesn't report it); then the type rule isn't applied. */
    data class State(val connected: Boolean, val unmetered: Boolean, val type: NetType? = null) {
        fun allows(rule: NetworkRule) = connected && (!rule.avoidMetered || unmetered) && (type == null || type in rule.types)
    }

    val state: StateFlow<State>
}
