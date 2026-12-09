package dev.saganak.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

class AndroidNetworkMonitor(context: Context) : NetworkMonitor {

    private val cm = context.getSystemService(ConnectivityManager::class.java)
    private val _state = MutableStateFlow(currentState())
    override val state: StateFlow<NetworkMonitor.State> = _state.asStateFlow()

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

    private fun currentState(): NetworkMonitor.State =
        cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }?.toState() ?: NetworkMonitor.State(connected = false, unmetered = false)

    private fun NetworkCapabilities.toState() = NetworkMonitor.State(
        connected = hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET),
        unmetered = hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ||
            hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET),
    )
}
