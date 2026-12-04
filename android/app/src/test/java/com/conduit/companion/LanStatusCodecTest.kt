package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.Inet4Address
import java.net.InetAddress

class LanStatusCodecTest {
    private fun v4(s: String) = InetAddress.getByName(s) as Inet4Address

    /** Same bytes as the Rust `round_trip_and_layout` test. */
    @Test
    fun hotspotLayoutMatchesRust() {
        val body = LanStatusCodec.encode(
            LanStatusCodec.LanStatus(true, true, 27777, listOf(v4("10.20.30.175"), v4("192.168.1.23"))),
        )
        assertArrayEquals(
            byteArrayOf(0b11, 0x81.toByte(), 0x6C, 2, 10, 20, 30, 175.toByte(), 192.toByte(), 168.toByte(), 1, 23),
            body,
        )
    }

    @Test
    fun wirelessModeOffIsLoopbackOnlyWithNoHosts() {
        // Hosts passed while not listening are never reported.
        val body = LanStatusCodec.encode(LanStatusCodec.LanStatus(false, false, 27777, listOf(v4("10.20.30.175"))))
        assertArrayEquals(byteArrayOf(0, 0x81.toByte(), 0x6C, 0), body)
    }

    @Test
    fun dropsUnreportableHostsAndCapsTheList() {
        val hosts = listOf(
            "8.8.8.8", "127.0.0.1", "192.0.0.4", "100.64.0.1", "0.0.0.0", "255.255.255.255",
            "10.20.30.175", "10.20.30.175", "172.16.0.2", "169.254.7.7", "192.168.43.1", "10.0.0.9",
        ).map(::v4)
        val body = LanStatusCodec.encode(LanStatusCodec.LanStatus(true, true, 27777, hosts))
        assertEquals(LanStatusCodec.MAX_HOSTS, body[3].toInt())
        val reported = (0 until body[3].toInt()).map { i ->
            InetAddress.getByAddress(body.copyOfRange(4 + 4 * i, 8 + 4 * i)).hostAddress
        }
        assertEquals(listOf("10.20.30.175", "172.16.0.2", "169.254.7.7", "192.168.43.1"), reported)
    }

    @Test
    fun reportableMatchesRust() {
        for (good in listOf("10.0.0.1", "172.16.5.4", "172.31.255.254", "192.168.43.1", "169.254.3.9")) {
            assertTrue(good, LanStatusCodec.isReportable(v4(good)))
        }
        for (bad in listOf("8.8.8.8", "127.0.0.1", "0.0.0.0", "255.255.255.255", "100.64.0.1", "192.0.0.4", "172.32.0.1")) {
            assertFalse(bad, LanStatusCodec.isReportable(v4(bad)))
        }
    }

    /** The V2437 on its own hotspot: `ap0`, USB tethering `rndis0`, CLAT `v4-ccmni2`, no `wlan0`. */
    @Test
    fun hotspotPhoneReportsSoftApButNotUsbTetherOrClat() {
        fun iface(name: String, ip: String, loopback: Boolean = false) =
            NetworkAddressHelper.InterfaceSnapshot(name, isUp = true, isLoopback = loopback, addresses = listOf(InetAddress.getByName(ip)))
        val reported = NetworkAddressHelper.selectLanReportIps(
            listOf(
                iface("lo", "127.0.0.1", loopback = true),
                iface("v4-ccmni2", "192.0.0.4"),
                iface("rndis0", "10.40.50.172"),
                iface("ap0", "10.20.30.175"),
                iface("ccmni2", "10.70.1.2"),
                iface("usb0", "192.168.42.129"),
                iface("ncm0", "192.168.50.1"),
            ),
        )
        assertEquals(listOf("10.20.30.175"), reported.map { it.hostAddress })
    }

    @Test
    fun routerLanReportsWlan() {
        val reported = NetworkAddressHelper.selectLanReportIps(
            listOf(
                NetworkAddressHelper.InterfaceSnapshot("wlan0", true, false, listOf(InetAddress.getByName("192.168.1.42"))),
                NetworkAddressHelper.InterfaceSnapshot("rmnet_data0", true, false, listOf(InetAddress.getByName("10.22.33.44"))),
            ),
        )
        assertEquals(listOf("192.168.1.42"), reported.map { it.hostAddress })
    }
}
