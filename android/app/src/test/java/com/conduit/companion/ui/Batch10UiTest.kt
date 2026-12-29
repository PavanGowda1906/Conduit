package com.conduit.companion.ui

import com.conduit.companion.PairingProtocol
import com.conduit.companion.QrPairState
import com.conduit.companion.QrPhase
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Batch 10 (Compose polish) pure-logic checks; no Compose test runtime on this project. */
class Batch10UiTest {
    private fun status(pair: PairState, access: List<AccessItem> = allAccess(true)) = CompanionStatus(
        link = LinkState.Waiting, lanListening = false, wirelessEnabled = false, pairState = pair, peerId = null,
        computerName = null, pairing = null, pairingError = null, localIps = emptyList(), callAwareness = false,
        hasTelephony = true, access = access,
    )

    private fun allAccess(granted: Boolean, except: Set<AccessId> = emptySet()) = AccessId.entries.map {
        AccessItem(it, it.name, "", "info", granted && it !in except, required = true, actionLabel = null)
    }

    @Test
    fun coldStartNeverShowsAPairedPhoneAsUnpaired() {
        // R-76: Loading is kept apart from Unpaired and is never shown.
        assertEquals(PairState.Loading, PairState.of(loaded = false, isPaired = false))
        assertEquals(PairState.Loading, PairState.of(loaded = false, isPaired = true))
        assertEquals(PairState.Paired, PairState.of(loaded = true, isPaired = true))
        assertEquals(PairState.Unpaired, PairState.of(loaded = true, isPaired = false))
        assertFalse(PairState.shouldShow(status(PairState.Loading), null))
        assertTrue(PairState.shouldShow(status(PairState.Paired), null))
        assertFalse(status(PairState.Loading).paired)
        val shown = status(PairState.Unpaired)
        assertFalse(PairState.shouldShow(shown.copy(), shown)) // equal: no recomposition
    }

    @Test
    fun qrPairStateHoldsEachFactOnce() {
        // R-77: closing the camera puts the torch out in the same value the button draws.
        val lit = QrPairState().cameraOpened(flash = true).torchToggled()
        assertTrue(lit.torchOn)
        assertTrue(lit.showTorch)
        assertFalse(lit.cameraClosed().torchOn)
        // No flash: the toggle does nothing.
        assertFalse(QrPairState().torchToggled().torchOn)
        // Phases derive busy / retry / replace flags; they cannot disagree.
        val asking = lit.askReplace("conduit://pair?x", "replace?")
        assertTrue(asking.busy && asking.confirmReplace && !asking.submitting)
        val failed = asking.failed("kept")
        assertTrue(failed.canRetry && !failed.busy)
        val paired = lit.submitting("…").paired("Mac", "123456", "ok")
        assertTrue(paired.pairedDone)
        assertFalse(paired.showTorch)
        assertFalse(paired.torchOn)
        assertEquals(QrPhase.Paired("Mac", "123456"), paired.phase)
        assertFalse(paired.torchToggled().torchOn)
    }

    @Test
    fun accessIdsAreTypedAndLookupsNeverThrow() {
        // R-79: a missing item reads as "not granted" instead of crashing composition.
        val s = status(PairState.Paired, access = allAccess(true).filter { it.id != AccessId.Camera })
        assertNull(s.access(AccessId.Camera))
        assertFalse(s.granted(AccessId.Camera))
        assertTrue(s.granted(AccessId.Input))
    }

    @Test
    fun restrictedSettingsHelpCoversAccessibilityToo() {
        // R-84: notification access granted but Conduit Input missing still shows the help, once it was tried.
        val inputMissing = status(PairState.Paired, allAccess(true, except = setOf(AccessId.Input)))
        assertFalse("an optional switch nobody touched is not blocked", inputMissing.showRestrictedHelp(33))
        val tried = inputMissing.copy(inputTried = true)
        assertTrue(tried.showRestrictedHelp(33))
        assertFalse(tried.showRestrictedHelp(32))
        assertFalse(status(PairState.Paired).copy(inputTried = true).showRestrictedHelp(36))
        assertTrue(status(PairState.Paired, allAccess(true, except = setOf(AccessId.Notifications))).showRestrictedHelp(36))
        assertFalse(status(PairState.Paired).showRestrictedHelp(36))
    }

    @Test
    fun spokenLabelsForIconsCountdownAndBadges() {
        // R-74.
        assertEquals("2 minutes left", A11yText.countdown(120))
        assertEquals("1 minute 5 seconds left", A11yText.countdown(65))
        assertEquals("1 second left", A11yText.countdown(1))
        assertEquals("0 seconds left", A11yText.countdown(-3))
        assertEquals("Turn flashlight on", A11yText.torch(false))
        assertEquals("Access", A11yText.navItem("Access", 0))
        assertEquals("Access, 2 items need attention", A11yText.navItem("Access", 2))
        assertEquals("Security code 1 2 3, 4 5 6", UiText.sasCode("123456"))
    }

    @Test
    fun pairingLimitsAreStatedFromTheProtocolConstants() {
        // R-83.
        assertEquals("Pairing stopped after ${PairingProtocol.MAX_FAILED_ATTEMPTS} wrong tries. Get a new code and try again.", UiText.pairingLocked())
        assertEquals("This code has expired after ${PairingProtocol.TTL_MS / 1000} seconds. Get a new one and try again.", UiText.pairingExpired())
    }
}
