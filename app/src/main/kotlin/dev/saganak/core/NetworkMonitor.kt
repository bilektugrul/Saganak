package dev.saganak.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class NetworkMonitor(context: Context) {

    data class State(val connected: Boolean, val unmetered: Boolean) {
        fun allows(wifiOnly: Boolean) = connected && (!wifiOnly || unmetered)
    }

    private val cm = context.getSystemService(ConnectivityManager::class.java)
    private val _state = MutableStateFlow(currentState())
    val state: StateFlow<State> = _state.asStateFlow()

    init {
        cm.registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                _state.value = caps.toState()
            }

            override fun onLost(network: Network) {
                _state.value = currentState()
            }
        })
    }

    private fun currentState(): State =
        cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }?.toState() ?: State(connected = false, unmetered = false)

    private fun NetworkCapabilities.toState() = State(
        connected = hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET),
        unmetered = hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ||
            hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
    )
}
