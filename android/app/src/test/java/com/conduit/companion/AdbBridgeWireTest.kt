package com.conduit.companion

import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class AdbBridgeWireTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    @Test
    fun `status round trips and matches the rust layout`() {
        val armed = AdbBridgeStatus(enabled = true, armedPort = 64946)
        // 64946 = 0xFDB2, little-endian: the same bytes as Rust status_wire_layout.
        assertArrayEquals(byteArrayOf(1, 0xB2.toByte(), 0xFD.toByte()), AdbBridgeWire.encodeStatus(armed))
        assertArrayEquals(byteArrayOf(0, 0, 0), AdbBridgeWire.encodeStatus(AdbBridgeStatus.DISABLED))
        for (s in listOf(
            AdbBridgeStatus.DISABLED,
            AdbBridgeStatus(enabled = true),
            AdbBridgeStatus(true, AdbBridgeWire.ARMED_PORT_MIN),
            AdbBridgeStatus(true, AdbBridgeWire.SHARED_ADB_PORT),
            armed,
            AdbBridgeStatus(true, AdbBridgeWire.ARMED_PORT_MAX),
        )) {
            assertEquals(s, AdbBridgeWire.decodeStatus(AdbBridgeWire.encodeStatus(s)))
        }
    }

    @Test
    fun `invariants hold at construction and on the wire`() {
        assertTrue(AdbBridgeWire.isValidArmedPort(AdbBridgeWire.SHARED_ADB_PORT))
        for (p in intArrayOf(1, 5037, 5554, 5556, 27777, AdbBridgeWire.ARMED_PORT_MIN - 1, 65536)) {
            assertFalse(AdbBridgeWire.isValidArmedPort(p))
            assertThrows(IllegalArgumentException::class.java) { AdbBridgeStatus(true, p) }
        }
        assertThrows(IllegalArgumentException::class.java) { AdbBridgeStatus(false, 50000) }
        // 5037 on the wire, and an armed port while disabled.
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeStatus(byteArrayOf(1, 0xAD.toByte(), 0x13)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeStatus(byteArrayOf(0, 0x50, 0xC3.toByte())) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeStatus(byteArrayOf(2, 0, 0)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeStatus(byteArrayOf(1, 0)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeStatus(byteArrayOf(1, 0, 0, 0)) }
    }

    @Test
    fun `request bodies are strict`() {
        assertEquals(64946, AdbBridgeWire.decodeArm(byteArrayOf(0xB2.toByte(), 0xFD.toByte())))
        assertEquals(5555, AdbBridgeWire.decodeArm(byteArrayOf(0xB3.toByte(), 0x15)))
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeArm(byteArrayOf(0xAD.toByte(), 0x13)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeArm(byteArrayOf(0, 0)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeArm(byteArrayOf(0xB2.toByte())) }
        assertTrue(AdbBridgeWire.decodeSetEnabled(byteArrayOf(1)))
        assertFalse(AdbBridgeWire.decodeSetEnabled(byteArrayOf(0)))
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeSetEnabled(byteArrayOf(2)) }
        assertThrows(ProtocolException::class.java) { AdbBridgeWire.decodeSetEnabled(byteArrayOf()) }
    }

    @Test
    fun `readiness needs both the switch and a port`() {
        assertFalse(AdbBridgeStatus.DISABLED.isReady)
        assertFalse(AdbBridgeStatus(enabled = true).isReady)
        assertTrue(AdbBridgeStatus(true, 50000).isReady)
        assertNull(AdbBridgeStatus(enabled = true).armedPort)
    }

    /** Same vector the Rust `rpc::tests::hello_with_features_golden` test checks. */
    @Test
    fun `hello with features matches rust golden`() {
        val body = Rpc.encodeHello(
            36, "0.1.0", "V2437",
            Rpc.CAP_SESSION_ROLES or Rpc.CAP_ADB_BRIDGE,
            AdbBridgeStatus(enabled = true, armedPort = 64946),
        )
        val golden = File("../../crates/conduit-protocol/testdata/hello_features.hex").readText().trim()
        assertEquals(golden, hex(body))
    }

    @Test
    fun `hello without features keeps the older byte layout`() {
        val old = Rpc.encodeHello(35, "0.1.0", "V2401")
        val withTail = Rpc.encodeHello(35, "0.1.0", "V2401", 0, AdbBridgeStatus.DISABLED)
        assertEquals(old.size + 4 + AdbBridgeWire.STATUS_WIRE_LEN, withTail.size)
        assertArrayEquals(old, withTail.copyOf(old.size))
    }

    @Test
    fun `capability bits match rust`() {
        assertEquals(1, Rpc.CAP_SESSION_ROLES)
        assertEquals(2, Rpc.CAP_ADB_BRIDGE)
    }
}
