package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Test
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
}
