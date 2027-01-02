package com.conduit.companion

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.Socket

/** A computer gets no access before its user confirmed the codes. */
class HeldPairingTest {
    private val idA = "a".repeat(32)
    private val idB = "b".repeat(32)
    private var clock = 0L
    private val timers = mutableListOf<() -> Unit>()
    private val slot = HeldPairing(ttlMs = 100, now = { clock }, schedule = { _, run ->
        timers += run
        { timers.remove(run) }
    })

    private fun creds(id: String) = PairedCredentials(ByteArray(32) { 7 }, id, "PC", "123456")

    @Test
    fun handsThePairingOutOnceAndOnlyByItsName() {
        slot.hold(creds(idA)) {}
        assertNull(slot.take(idB))
        assertArrayEquals(ByteArray(32) { 7 }, slot.take(idA)!!.sessionKey)
        assertNull(slot.take(idA))
        assertTrue("the timer went with it", timers.isEmpty())
    }

    /** The notice with the code goes away with the pairing, however that ends. */
    @Test
    fun saysOnceThatItEnded() {
        var ended = 0
        fun hold(id: String) = slot.hold(creds(id), onEnd = { ended++ }) {}
        hold(idA)
        assertTrue(slot.holds(idA))
        assertEquals(0, ended)
        slot.take(idA)
        assertEquals("confirmed", 1, ended)
        hold(idA)
        slot.drop(idA)
        assertEquals("refused", 2, ended)
        hold(idA)
        hold(idB)
        assertEquals("replaced", 3, ended)
        timers.single()()
        assertEquals("expired", 4, ended)
        slot.drop()
        assertEquals(4, ended)
        assertFalse(slot.holds(idB))
    }

    /** Saved, then the app was started again before the computer had its answer. */
    @Test
    fun aConfirmationAskedAgainFindsTheSavedPairing() {
        fun before(snapshot: PairingSessionManager.Snapshot, stored: String?) =
            PairingSessionManager.savedBefore(idA, snapshot) { stored }
        val fresh = PairingSessionManager.Snapshot(false, null, null, null, null)
        assertTrue(before(fresh, idA))
        assertFalse(before(fresh, idB))
        assertFalse(before(fresh, null))
        assertFalse(PairingSessionManager.savedBefore(idA, fresh) { error("keystore") })
        assertTrue(before(fresh.copy(isPaired = true, peerId = idA, loaded = true), null))
        assertFalse("unpaired since", before(fresh.copy(loaded = true), idA))
    }

    /** The pairing server wipes its own copy right after the exchange. */
    @Test
    fun keepsItsOwnCopyOfTheKey() {
        val original = creds(idA)
        slot.hold(original) {}
        original.wipe()
        assertArrayEquals(ByteArray(32) { 7 }, slot.take(idA)!!.sessionKey)
    }

    @Test
    fun aRefusedPairingIsGone() {
        slot.hold(creds(idA)) {}
        assertFalse(slot.drop(idB))
        assertTrue(slot.drop(idA))
        assertNull(slot.take(idA))
        assertFalse(slot.drop())
    }

    @Test
    fun anOldPairingIsGoneEvenBeforeItsTimerRuns() {
        slot.hold(creds(idA)) {}
        clock = 100
        assertNull(slot.take(idA))
    }

    @Test
    fun theTimerWipesItAndSaysSo() {
        var expired = 0
        slot.hold(creds(idA)) { expired++ }
        timers.toList().forEach { it() }
        assertEquals(1, expired)
        assertNull(slot.take(idA))
    }

    @Test
    fun aNewerPairingReplacesTheOlder() {
        var expired = 0
        slot.hold(creds(idA)) { expired++ }
        val oldTimer = timers.single()
        slot.hold(creds(idB)) {}
        oldTimer() // Already running when it was cancelled.
        assertEquals(0, expired)
        assertNull(slot.take(idA))
        assertEquals(idB, slot.take(idB)!!.peerId)
    }

    @Test
    fun outlivesTheTwoMinutesOfTheComputer() {
        assertTrue(HeldPairing.TTL_MS > PairingProtocol.TTL_MS)
    }

    @Test
    fun aHeldPairingIsNotShownAsPaired() {
        val done = PairingServerState.Completed(idA, "PC", "123456")
        assertEquals(PairingServerState.AwaitingConfirm(idA, "PC", "123456"), PairingSessionManager.shownState(done, hold = true))
        assertEquals(done, PairingSessionManager.shownState(done, hold = false))
        assertEquals(PairingServerState.Expired, PairingSessionManager.shownState(PairingServerState.Expired, hold = true))
    }

    /** The whole exchange over a real socket: both sides have the key, and the phone only holds it. */
    @Test
    fun aFinishedExchangeOnlyHoldsTheKey() {
        val server = PairingServer(deviceName = "Phone", maxFailedAttempts = 1, onPersist = { slot.hold(it) {} }).start()
        val uri = PairingUri.parse(server.uriString)
        val pc = Socket(uri.host, uri.port).use { PairingClient.runInitiator(it, uri, "PC") }
        server.join()
        val phone = slot.take(pc.peerId)!!
        assertArrayEquals(pc.sessionKey, phone.sessionKey)
        assertEquals(pc.sasCode, phone.sasCode)
    }
}
