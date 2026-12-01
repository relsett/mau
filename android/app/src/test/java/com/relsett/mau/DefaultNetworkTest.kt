package com.relsett.mau

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DefaultNetworkTest {
    private val wifi = setOf(1)
    private val vpnOnWifi = setOf(1, 4)
    private val vpnOnCellular = setOf(0, 4)

    @Test fun theNetworkThereAtStartIsNoChange() {
        val net = DefaultNetwork("wifi", wifi)
        assertFalse(net.now("wifi", null))
        assertFalse(net.now("wifi", wifi))
    }

    @Test fun anotherNetworkIsAChange() {
        val net = DefaultNetwork<String>(null, null)
        assertTrue("one after none", net.now("wifi", null))
        assertFalse("its capabilities, right after", net.now("wifi", wifi))
        assertTrue(net.now("cellular", null))
        assertTrue(net.lost("wifi"))
    }

    @Test fun behindAVPNTheNetworkUnderItIsAChange() {
        val net = DefaultNetwork("vpn", vpnOnWifi)
        assertFalse(net.now("vpn", vpnOnWifi))
        assertTrue("Wi-Fi gave way to cellular", net.now("vpn", vpnOnCellular))
        assertFalse(net.now("vpn", vpnOnCellular))
        assertTrue("nothing under it", net.now("vpn", setOf(4)))
        assertTrue("Wi-Fi is back", net.now("vpn", vpnOnWifi))
    }

    @Test fun aLostNetworkIsAChangeAndTheNextOneToo() {
        val net = DefaultNetwork("wifi", wifi)
        assertTrue(net.lost("wifi"))
        assertTrue(net.now("wifi", null))
        assertFalse(net.now("wifi", wifi))
        assertTrue("another one going may be news", net.lost("cellular"))
        assertFalse(net.now("wifi", wifi))
    }
}
