package dev.saganak.core

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import dev.saganak.data.NetType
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
        // The system reports capped networks, such as Wi-Fi sharing a phone's internet, as "metered".
        unmetered = hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) ||
            Build.VERSION.SDK_INT >= 30 && hasCapability(NetworkCapabilities.NET_CAPABILITY_TEMPORARILY_NOT_METERED),
        type = when {
            hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) || hasTransport(NetworkCapabilities.TRANSPORT_USB) -> NetType.WIRED
            hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> NetType.WIFI
            hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> NetType.CELLULAR
            else -> null
        },
    )
}
