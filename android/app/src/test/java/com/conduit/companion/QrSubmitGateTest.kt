package com.conduit.companion

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** R-70 failed-code memory, F-01 replace confirmation, R-71 permanent-denial routing. */
class QrSubmitGateTest {
    private val a = "conduit://pair?v=3&t=aaaa"
    private val b = "conduit://pair?v=3&t=bbbb"

    @Test
    fun failedCodeIsNotResubmittedFromTheCamera() {
        val gate = QrSubmitGate()
        assertTrue(gate.admitFromCamera(a))
        gate.block(a)
        // The same QR stays in frame: every decode tick is refused.
        repeat(20) { assertFalse(gate.admitFromCamera(a)) }
        assertTrue(gate.hasBlocked)
    }

    @Test
    fun differentCodeClearsTheMemory() {
        val gate = QrSubmitGate()
        gate.block(a)
        assertTrue(gate.admitFromCamera(b))
        assertFalse(gate.hasBlocked)
        // The old code is allowed again once the camera has moved on.
        assertTrue(gate.admitFromCamera(a))
    }

    @Test
    fun tryAgainOrManualEntryAllowsTheSameCode() {
        val gate = QrSubmitGate()
        gate.block(a)
        gate.reset()
        assertTrue(gate.admitFromCamera(a))
    }

    @Test
    fun firstPairingNeverAsksAndReplacingAsksUntilConfirmed() {
        assertFalse(PairingReplacePolicy.needsConfirmation(hasStoredPairing = false, confirmed = false))
        assertFalse(PairingReplacePolicy.needsConfirmation(hasStoredPairing = false, confirmed = true))
        assertTrue(PairingReplacePolicy.needsConfirmation(hasStoredPairing = true, confirmed = false))
        assertFalse(PairingReplacePolicy.needsConfirmation(hasStoredPairing = true, confirmed = true))
    }

    @Test
    fun permanentDenialRoutesToSettings() {
        // Asked before, no rationale either side, denied: Android showed no dialog.
        assertTrue(PermissionDenialPolicy.shouldOpenSettings(false, askedBefore = true, rationaleBefore = false, rationaleAfter = false))
    }

    @Test
    fun ordinaryDenialsDoNotRoute() {
        // Granted.
        assertFalse(PermissionDenialPolicy.shouldOpenSettings(true, true, false, false))
        // First denial: Android now offers a rationale.
        assertFalse(PermissionDenialPolicy.shouldOpenSettings(false, false, false, true))
        // Second denial, the one that makes it permanent: the dialog was shown, rationale was true before.
        assertFalse(PermissionDenialPolicy.shouldOpenSettings(false, true, true, false))
        // First-ever request dismissed by tapping outside: false/false but never asked before.
        assertFalse(PermissionDenialPolicy.shouldOpenSettings(false, false, false, false))
        // "Before" lost (activity recreated mid-dialog): unknown never routes.
        assertFalse(PermissionDenialPolicy.shouldOpenSettings(false, true, null, false))
    }
}
