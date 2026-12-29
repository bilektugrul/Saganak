package dev.saganak.service

import android.content.Context
import android.net.wifi.WifiManager
import android.os.Build
import android.os.PowerManager

/** Keeps the CPU and Wi-Fi from sleeping and slowing a transfer while the screen is off. */
class TransferLocks(context: Context, name: String) {
    private val wake = context.getSystemService(PowerManager::class.java)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, name)
        .apply { setReferenceCounted(false) }

    @Suppress("DEPRECATION")
    private val wifi = context.applicationContext.getSystemService(WifiManager::class.java)
        ?.createWifiLock(
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            else WifiManager.WIFI_MODE_FULL_HIGH_PERF,
            name,
        )
        ?.apply { setReferenceCounted(false) }

    /** Holds them for at most [ms] unless called again. */
    fun hold(ms: Long) {
        wake.acquire(ms)
        if (wifi?.isHeld == false) wifi.acquire()
    }

    fun release() {
        runCatching { if (wake.isHeld) wake.release() }
        runCatching { if (wifi?.isHeld == true) wifi.release() }
    }
}
