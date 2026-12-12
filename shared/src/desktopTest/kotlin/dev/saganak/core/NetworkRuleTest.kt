package dev.saganak.core

import dev.saganak.data.NetType
import dev.saganak.data.NetworkRule
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NetworkRuleTest {

    private fun state(type: NetType?, unmetered: Boolean = true) = NetworkMonitor.State(connected = true, unmetered = unmetered, type = type)

    @Test fun meteredConnectionWaitsOnlyWhenAvoided() {
        assertTrue(state(NetType.WIFI, unmetered = false).allows(NetworkRule()))
        assertFalse(state(NetType.WIFI, unmetered = false).allows(NetworkRule(avoidMetered = true)))
        assertTrue(state(NetType.WIFI).allows(NetworkRule(avoidMetered = true)))
    }

    @Test fun uncheckedTypeWaitsAndUnknownTypePasses() {
        val wiredOnly = NetworkRule(types = setOf(NetType.WIRED))
        assertTrue(state(NetType.WIRED).allows(wiredOnly))
        assertFalse(state(NetType.WIFI).allows(wiredOnly))
        assertTrue(state(null).allows(wiredOnly))
        assertFalse(NetworkMonitor.State(connected = false, unmetered = true, type = NetType.WIRED).allows(wiredOnly))
    }
}
