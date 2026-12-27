package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.Inet4Address
import java.net.InetAddress

class NetworkAddressHelperTest {
    @Test
    fun filtersCellularVpnLoopbackPublicAndPrefersSoftApAndWifi() {
        val selected = NetworkAddressHelper.selectCandidateIps(
            listOf(
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "lo",
                    isUp = true,
                    isLoopback = true,
                    addresses = listOf(InetAddress.getByName("127.0.0.1")),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "rmnet_data0",
                    isUp = true,
                    isLoopback = false,
                    addresses = listOf(InetAddress.getByName("10.22.33.44")),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "tun0",
                    isUp = true,
                    isLoopback = false,
                    addresses = listOf(InetAddress.getByName("10.8.0.2")),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "eth0",
                    isUp = true,
                    isLoopback = false,
                    addresses = listOf(
                        InetAddress.getByName("8.8.8.8"),
                        InetAddress.getByName("172.16.5.9"),
                    ),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "swlan0",
                    isUp = true,
                    isLoopback = false,
                    addresses = listOf(InetAddress.getByName("192.168.43.1")),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "wlan0",
                    isUp = true,
                    isLoopback = false,
                    addresses = listOf(
                        InetAddress.getByName("169.254.1.5"),
                        InetAddress.getByName("192.168.1.42"),
                        InetAddress.getByName("fe80::1"),
                    ),
                ),
                NetworkAddressHelper.InterfaceSnapshot(
                    name = "ap0",
                    isUp = false,
                    isLoopback = false,
                    addresses = listOf(InetAddress.getByName("192.168.49.1")),
                ),
            ),
        )

        assertEquals(
            listOf("192.168.43.1", "192.168.1.42", "172.16.5.9", "169.254.1.5"),
            selected,
        )
    }

    private fun iface(name: String, vararg cidrs: String, isUp: Boolean = true) =
        NetworkAddressHelper.InterfaceSnapshot(
            name = name,
            isUp = isUp,
            isLoopback = name == "lo",
            addresses = cidrs.map { InetAddress.getByName(it.substringBefore('/')) },
            prefixes = cidrs.map { InetAddress.getByName(it.substringBefore('/')) to it.substringAfter('/').toInt() },
        )

    private val pixelOnHotspotAnd5g = listOf(
        iface("lo", "127.0.0.1/8"),
        iface("rmnet_data1", "10.71.4.9/30"),
        iface("v4-rmnet_data1", "192.0.0.4/32"),
        iface("tun0", "10.8.0.2/24"),
        iface("ap0", "192.168.43.1/24"),
        iface("wlan0", "192.168.1.42/24"),
    )

    @Test
    fun cidrMatchPicksHotspotInterfaceForMacOnSoftApSubnet() {
        val match = NetworkAddressHelper.findMatchingLocalAddress(
            InetAddress.getByName("192.168.43.77"),
            pixelOnHotspotAnd5g,
        )
        assertEquals("ap0", match?.interfaceName)
        assertEquals(InetAddress.getByName("192.168.43.1"), match?.address)
        assertEquals(24, match?.prefixLength)
    }

    @Test
    fun cidrMatchPicksWifiClientInterfaceAndNeverCellularOrClat() {
        val match = NetworkAddressHelper.findMatchingLocalAddress(
            InetAddress.getByName("192.168.1.20"),
            pixelOnHotspotAnd5g,
        )
        assertEquals("wlan0", match?.interfaceName)
        // Cellular / CLAT / VPN subnets are never chosen even when they would contain the host.
        assertNull(NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("10.71.4.10"), pixelOnHotspotAnd5g))
        assertNull(NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("10.8.0.9"), pixelOnHotspotAnd5g))
        assertNull(NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("172.20.0.5"), pixelOnHotspotAnd5g))
    }

    @Test
    fun cidrMatchPrefersLongestPrefixAndSkipsDownOrPublic() {
        val interfaces = listOf(
            iface("eth0", "10.0.0.5/8"),
            iface("wlan0", "10.0.1.7/24"),
            iface("wlan1", "10.0.1.8/24", isUp = false),
        )
        assertEquals("wlan0", NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("10.0.1.50"), interfaces)?.interfaceName)
        assertEquals("eth0", NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("10.9.9.9"), interfaces)?.interfaceName)
        assertNull(NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("8.8.8.8"), interfaces))
        assertNull(NetworkAddressHelper.findMatchingLocalAddress(InetAddress.getByName("127.0.0.1"), interfaces))
    }

    @Test
    fun sameSubnetMasksCorrectly() {
        fun bits(ip: String): Int = (InetAddress.getByName(ip) as Inet4Address).address
            .fold(0) { acc, b -> (acc shl 8) or (b.toInt() and 0xFF) }
        assertTrue(NetworkAddressHelper.sameSubnet(bits("192.168.43.1"), bits("192.168.43.254"), 24))
        assertFalse(NetworkAddressHelper.sameSubnet(bits("192.168.43.1"), bits("192.168.44.1"), 24))
        assertTrue(NetworkAddressHelper.sameSubnet(bits("172.16.0.1"), bits("172.31.255.255"), 12))
        assertFalse(NetworkAddressHelper.sameSubnet(bits("10.0.0.1"), bits("10.0.0.2"), 32))
    }

    private fun iface(name: String, ip: String, prefix: Int, up: Boolean = true) = InetAddress.getByName(ip).let { a ->
        NetworkAddressHelper.InterfaceSnapshot(name, up, false, listOf(a), listOf(a to prefix))
    }

    private val lanInterfaces = listOf(
        iface("wlan0", "192.168.1.20", 24),
        iface("ap0", "10.42.0.1", 24),
        iface("eth0", "172.16.5.9", 16),
        iface("rmnet_data0", "10.22.33.44", 30),
        iface("ccmni1", "10.100.0.7", 8),
        iface("tun0", "10.8.0.2", 24),
        iface("rndis0", "192.168.42.129", 24),
        iface("wlan1", "fe80::1", 64),
    )

    private fun peer(local: String, remote: String) =
        NetworkAddressHelper.isLanPeer(InetAddress.getByName(local), InetAddress.getByName(remote), lanInterfaces)

    @Test
    fun ethernetIsNamedByThePhonesEndOfTheConnection() {
        for (i in lanInterfaces) {
            assertEquals(i.name, i.name == "eth0", NetworkAddressHelper.isEthernet(i.addresses.single(), lanInterfaces))
        }
        assertFalse(NetworkAddressHelper.isEthernet(null, lanInterfaces))
        val cellular = iface("seth_lte0", "10.0.0.2", 30)
        assertFalse(NetworkAddressHelper.isEthernet(cellular.addresses.single(), listOf(cellular)))
    }

    @Test
    fun wildcardListenerAcceptsOnlyWifiHotspotAndEthernetSubnets() {
        // F-08: the interface that received the socket decides, not only the source range.
        assertTrue(peer("192.168.1.20", "192.168.1.50"))
        assertTrue(peer("10.42.0.1", "10.42.0.77"))
        assertTrue(peer("172.16.5.9", "172.16.200.3"))
        assertTrue(peer("fe80::1", "fe80::abcd"))
        assertTrue(peer("::ffff:192.168.1.20", "::ffff:192.168.1.50")) // IPv4-mapped on a dual-stack socket
        // Cellular, VPN and USB tethering interfaces are refused even with private sources.
        assertFalse(peer("10.22.33.44", "10.22.33.45"))
        assertFalse(peer("10.100.0.7", "10.1.2.3"))
        assertFalse(peer("10.8.0.2", "10.8.0.9"))
        assertFalse(peer("192.168.42.129", "192.168.42.10"))
        // A LAN interface, but the peer is not on its subnet.
        assertFalse(peer("192.168.1.20", "192.168.2.50"))
        // Unknown local address (interface went away).
        assertFalse(peer("192.168.9.9", "192.168.9.10"))
        assertFalse(NetworkAddressHelper.isLanPeer(null, InetAddress.getByName("192.168.1.50"), lanInterfaces))
    }

    @Test
    fun everyReportedLanAddressIsAcceptedByTheListener() {
        // F-08: what sys.lan tells the Mac to dial must pass the listener's own check.
        val reported = NetworkAddressHelper.selectLanReportIps(lanInterfaces)
        assertTrue(reported.isNotEmpty())
        for (ip in reported) {
            val b = ip.address.copyOf().also { it[3] = (it[3] + 1).toByte() }
            assertTrue(ip.hostAddress, NetworkAddressHelper.isLanPeer(ip, InetAddress.getByAddress(b), lanInterfaces))
        }
    }
}
