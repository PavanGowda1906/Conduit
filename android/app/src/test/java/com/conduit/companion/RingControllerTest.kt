package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class RingControllerTest {
    private class FakeRing : RingPlatform {
        var volume = 3
        override val alarmVolume get() = volume
        override val alarmMaxVolume = 7
        var soundPlaying = false
        var failStart = false
        var task: (() -> Unit)? = null
        var lastDelay = 0L
        var cancelled = 0
        val volumes = mutableListOf<Int>()

        override fun setAlarmVolume(volume: Int) { this.volume = volume; volumes += volume }
        override fun startSound() {
            if (failStart) throw IllegalStateException("no sound")
            soundPlaying = true
        }
        override fun stopSound() { soundPlaying = false }
        override fun schedule(delayMs: Long, task: () -> Unit): () -> Unit {
            lastDelay = delayMs
            this.task = task
            return { cancelled++; this.task = null }
        }

        var persisted: Int? = null
        val persistLog = mutableListOf<Int?>()
        override fun persistSavedVolume(volume: Int?) { persisted = volume; persistLog += volume }
        override fun persistedSavedVolume(): Int? = persisted
    }

    private val platform = FakeRing()
    private val changes = mutableListOf<Boolean>()
    private val ring = RingController(platform) { changes += it }

    @Test
    fun durationIsClampedToOneToThirtySeconds() {
        assertEquals(1_000L, ring.start(0))
        assertEquals(1_000L, platform.lastDelay)
        assertEquals(30_000L, ring.start(10 * 60_000L))
        assertEquals(30_000L, platform.lastDelay)
        assertEquals(12_000L, ring.start(12_000))
        assertEquals(30_000L, DeviceCodec.clampRingDuration(Long.MAX_VALUE))
        assertEquals(1_000L, DeviceCodec.clampRingDuration(-5))
    }

    @Test
    fun raisesVolumeAndRestoresItOnStop() {
        ring.start(5_000)
        assertTrue(ring.isRinging)
        assertTrue(platform.soundPlaying)
        assertEquals(7, platform.volume)
        assertTrue(ring.stop())
        assertFalse(platform.soundPlaying)
        assertEquals(3, platform.volume)
        assertEquals(listOf(true, false), changes)
        assertFalse(ring.stop())
        assertEquals(3, platform.volume)
    }

    @Test
    fun restoresVolumeOnTimeout() {
        ring.start(5_000)
        platform.task!!.invoke()
        assertFalse(ring.isRinging)
        assertEquals(3, platform.volume)
        assertEquals(listOf(true, false), changes)
    }

    @Test
    fun restartKeepsTheOriginalVolumeNotTheRaisedOne() {
        ring.start(5_000)
        ring.start(8_000)
        assertEquals(1, platform.cancelled) // first timer replaced
        assertEquals(listOf(true), changes)
        ring.stop()
        assertEquals(3, platform.volume)
    }

    @Test
    fun restoresVolumeWhenStartingTheSoundFails() {
        platform.failStart = true
        val e = assertThrows(DeviceException::class.java) { ring.start(5_000) }
        assertEquals(500, e.status)
        assertFalse(ring.isRinging)
        assertEquals(3, platform.volume)
        assertTrue(changes.isEmpty())
    }

    @Test
    fun destroyWhileRingingRestoresVolume() {
        ring.start(30_000)
        ring.destroy()
        assertEquals(3, platform.volume)
        assertFalse(platform.soundPlaying)
        assertEquals(listOf(true, false), changes)
    }

    // ---- R-54

    @Test
    fun preRingVolumeIsPersistedBeforeRaisingAndClearedOnRestore() {
        ring.start(5_000)
        assertEquals(3, platform.persisted)
        // Persisted before the first raise.
        assertEquals(listOf<Int?>(3), platform.persistLog)
        assertEquals(listOf(7), platform.volumes)
        ring.stop()
        assertEquals(null, platform.persisted)
        assertEquals(3, platform.volume)
    }

    @Test
    fun restartAfterDeathWhileRingingRestoresTheOriginalVolume() {
        // The previous process died while ringing: volume at max, original on disk.
        platform.volume = 7
        platform.persisted = 2
        val fresh = RingController(platform)
        fresh.recoverAfterRestart()
        assertEquals(2, platform.volume)
        assertEquals(null, platform.persisted)
        fresh.recoverAfterRestart() // nothing left to do
        assertEquals(listOf(2), platform.volumes)
    }

    @Test
    fun ringStartedBeforeRecoveryStillRestoresTheTrueOriginal() {
        platform.volume = 7
        platform.persisted = 2
        val fresh = RingController(platform)
        fresh.start(5_000) // the max must not be recorded as the original
        fresh.stop()
        assertEquals(2, platform.volume)
        assertEquals(null, platform.persisted)
    }

    @Test
    fun recoveryIsANoOpWhileThisProcessRings() {
        ring.start(5_000)
        ring.recoverAfterRestart()
        assertEquals(7, platform.volume)
        ring.stop()
        assertEquals(3, platform.volume)
    }
}
