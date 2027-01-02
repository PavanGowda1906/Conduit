package com.conduit.companion

import android.content.Intent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UsbPairingTest {
    private val shell = 2000
    private val root = 0

    @Test
    fun opensOnlyForTheAdbShellOrRoot() {
        assertEquals(UsbPairing.Decision.Open, UsbPairing.decide(shell, userDisabled = false, paused = false))
        assertEquals(UsbPairing.Decision.Open, UsbPairing.decide(root, userDisabled = false, paused = false))
        // Any app uid (even one granted DUMP over adb) and the system server are refused.
        for (uid in listOf(1000, 10123, 99999)) {
            assertEquals(UsbPairing.Decision.Refuse("denied"), UsbPairing.decide(uid, userDisabled = false, paused = false))
        }
    }

    /** The phone user's "turned off" and "paused" always win over a Mac's request (F-50). */
    @Test
    fun respectsThePhoneUsersChoice() {
        assertEquals(UsbPairing.Decision.Refuse("off"), UsbPairing.decide(shell, userDisabled = true, paused = false))
        assertEquals(UsbPairing.Decision.Refuse("off"), UsbPairing.decide(shell, userDisabled = true, paused = true))
        assertEquals(UsbPairing.Decision.Refuse("paused"), UsbPairing.decide(shell, userDisabled = false, paused = true))
        // A foreign caller learns nothing about the user's state.
        assertEquals(UsbPairing.Decision.Refuse("denied"), UsbPairing.decide(10123, userDisabled = true, paused = true))
    }

    /** A zero-click pairing turns Wi-Fi on only when the user never chose; an explicit Off sticks. */
    @Test
    fun wirelessAfterPairingKeepsAnExplicitOff() {
        assertTrue(UsbPairing.wirelessAfterPairing(stored = null))
        assertTrue(UsbPairing.wirelessAfterPairing(stored = true))
        assertFalse(UsbPairing.wirelessAfterPairing(stored = false))
    }

    @Test
    fun windowIsShort() {
        assertTrue(UsbPairing.TTL_MS in 5_000L..60_000L)
        assertEquals("usb_pair", UsbPairing.PATH)
    }

    /** A phone app without these paths answers the held request with its state, never with a window. */
    @Test
    fun heldPairingHasPathsOfItsOwn() {
        assertEquals("usb_pair_held", UsbPairing.PATH_HELD)
        assertEquals("usb_pair_confirm", UsbPairing.PATH_CONFIRM)
        assertEquals("usb_pair_discard", UsbPairing.PATH_DISCARD)
    }

    @Test
    fun onlyRealPeerIdsAreLookedUp() {
        assertTrue(UsbPairing.validPeerId("0123456789abcdef0123456789abcdef"))
        for (bad in listOf(null, "", "0123", "0123456789ABCDEF0123456789ABCDEF", "0123456789abcdef0123456789abcde;")) {
            assertFalse(UsbPairing.validPeerId(bad))
        }
    }

    @Test
    fun bootReceiverHandlesBootAndUpdateOnly() {
        assertTrue(BootReceiver.shouldHandle(Intent.ACTION_BOOT_COMPLETED))
        assertTrue(BootReceiver.shouldHandle(Intent.ACTION_MY_PACKAGE_REPLACED))
        assertFalse(BootReceiver.shouldHandle(Intent.ACTION_PACKAGE_REPLACED))
        assertFalse(BootReceiver.shouldHandle(null))
    }

    @Test
    fun bootStartsOnlyAPairedPhoneThatIsNotTurnedOff() {
        assertTrue(BootReceiver.shouldStart(paired = true, userDisabled = false))
        assertFalse(BootReceiver.shouldStart(paired = true, userDisabled = true))
        assertFalse(BootReceiver.shouldStart(paired = false, userDisabled = false))
    }
}
