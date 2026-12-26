package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdbWifiKeeperTest {
    private fun decide(
        permission: Boolean = true,
        bridge: Boolean = true,
        revoked: Boolean = false,
        paired: Boolean = true,
        wifi: Boolean = true,
        enabled: Boolean = false,
    ) = AdbWifiKeeper.shouldEnable(permission, bridge, revoked, paired, wifi, enabled)

    @Test
    fun `turns Wireless debugging on only when every condition holds`() {
        assertTrue(decide())
    }

    @Test
    fun `never without the adb-granted permission, the switch, a pairing or Wi-Fi`() {
        assertFalse(decide(permission = false))
        assertFalse(decide(bridge = false))      // Wireless scrcpy off in the phone app
        assertFalse(decide(revoked = true))      // F-18: the phone's kill switch latched
        assertFalse(decide(paired = false))
        assertFalse(decide(wifi = false))        // Wireless debugging only runs on Wi-Fi
    }

    @Test
    fun `leaves it alone when it is already on`() {
        assertFalse(decide(enabled = true))
    }

    /** Rule 9: when Android clears it again (untrusted network), stop until the next boot. */
    @Test
    fun `gives up for this boot once Android refused`() {
        assertFalse(AdbWifiKeeper.shouldEnable(true, true, false, true, true, false, refused = true))
        assertTrue(AdbWifiKeeper.heldAfterWrite(1))
        assertFalse(AdbWifiKeeper.heldAfterWrite(0))
        assertFalse(AdbWifiKeeper.heldAfterWrite(null))
    }

    @Test
    fun `uses the platform setting name`() {
        assertEquals("adb_wifi_enabled", AdbWifiKeeper.SETTING)
    }
}
