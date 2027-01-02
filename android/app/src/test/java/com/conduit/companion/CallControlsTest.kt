package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class CallControlsTest {
    private class Phone(override val routes: Set<CallRoute> = emptySet()) : PhoneAudio {
        override var isMicrophoneMuted = false
        override var isSpeakerOn = false
        override var isInCall = true
        override var hasSilencedMicrophone = false
    }

    private class Line(var now: CallControls) : CallLine {
        val ran = mutableListOf<CallCommand>()
        override fun controls() = now
        override fun run(command: CallCommand) { ran += command }
    }

    private class Rig(val phone: Phone = Phone(), var allowed: Boolean? = false, var line: Line? = null) {
        var phase = CallPhase.OffHook
        var isEnabled = true
        val pushed = mutableListOf<CallControls>()
        val bridge = CallControlsBridge(
            PhoneAudioLine(phone),
            state = { CallState(true, true, isEnabled, phase != CallPhase.Idle, phase, true, 0) },
            isAllowed = { allowed }, handedOver = { line }, push = { pushed += it },
        )

        fun at(next: CallPhase) {
            phase = next
            bridge.changed()
        }
    }

    private fun golden(name: String) = File("../../crates/conduit-protocol/testdata/calls.hex").readLines()
        .first { it.startsWith("$name ") }.substringAfter(' ')

    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it) }

    private fun bytes(hex: String) = hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    @Test
    fun `the bytes are the computer's`() {
        val all = CallControls(
            canMute = true, canHold = true, canKeypad = true, canRoute = true, isMuted = true, route = CallRoute.Speaker,
            routes = setOf(CallRoute.Earpiece, CallRoute.Bluetooth, CallRoute.Speaker),
        )
        assertEquals(golden("controls"), hex(CallCodec.encodeControls(all)))
        assertEquals(golden("bare"), hex(CallCodec.encodeControls(CallControls(canMute = true, needsAllowing = true))))
        assertEquals(CallCommand.Mute(true), CallCodec.decodeCommand(bytes(golden("mute"))))
        assertEquals(CallCommand.Hold(false), CallCodec.decodeCommand(bytes(golden("unhold"))))
        assertEquals(CallCommand.Key('#'), CallCodec.decodeCommand(bytes(golden("key"))))
        assertEquals(CallCommand.Route(CallRoute.Bluetooth), CallCodec.decodeCommand(bytes(golden("route"))))
        for (bad in listOf("0261", "0002", "0300", "0303", "0400", "00", "000100")) {
            assertThrows(bad, ProtocolException::class.java) { CallCodec.decodeCommand(bytes(bad)) }
        }
    }

    @Test
    fun `without the call itself it can be muted, and says that there is more`() {
        val rig = Rig()
        assertEquals(CallControls(canMute = true, needsAllowing = true), rig.bridge.controls())
        rig.bridge.run(CallCommand.Mute(true))
        assertTrue(rig.phone.isMicrophoneMuted)
        assertThrows(DeviceException::class.java) { rig.bridge.run(CallCommand.Hold(true)) }
        rig.allowed = null
        assertFalse("this Android has no more", rig.bridge.controls().needsAllowing)
    }

    @Test
    fun `older Androids switch the speaker themselves`() {
        val rig = Rig(Phone(setOf(CallRoute.Earpiece, CallRoute.Speaker)), allowed = null)
        assertEquals(CallRoute.Earpiece, rig.bridge.controls().route)
        rig.bridge.run(CallCommand.Route(CallRoute.Speaker))
        assertEquals(CallRoute.Speaker, rig.bridge.controls().route)
        assertThrows(DeviceException::class.java) { rig.bridge.run(CallCommand.Route(CallRoute.Bluetooth)) }
        rig.at(CallPhase.OffHook)
        rig.at(CallPhase.Idle)
        assertFalse("the next call starts as always", rig.phone.isSpeakerOn)
    }

    @Test
    fun `the call itself comes first`() {
        val line = Line(CallControls(canMute = true, canHold = true))
        val rig = Rig(allowed = true, line = line)
        rig.bridge.run(CallCommand.Hold(true))
        rig.bridge.run(CallCommand.Mute(true))
        assertEquals(listOf(CallCommand.Hold(true), CallCommand.Mute(true)), line.ran)
        assertFalse(rig.phone.isMicrophoneMuted)
    }

    @Test
    fun `the microphone comes back when the call is over`() {
        val rig = Rig()
        rig.at(CallPhase.OffHook)
        rig.bridge.run(CallCommand.Mute(true))
        assertTrue(rig.phone.hasSilencedMicrophone)
        // Android still says "in a call" for a moment.
        rig.at(CallPhase.Idle)
        assertFalse(rig.phone.isMicrophoneMuted)
        assertFalse(rig.phone.hasSilencedMicrophone)
    }

    @Test
    fun `a new start of the app opens no microphone in a call that goes on`() {
        val phone = Phone().apply {
            isMicrophoneMuted = true
            hasSilencedMicrophone = true
        }
        // Before Android has said that there is a call.
        val rig = Rig(phone)
        rig.at(CallPhase.Idle)
        assertTrue(phone.isMicrophoneMuted)
        rig.at(CallPhase.OffHook)
        rig.at(CallPhase.Idle)
        assertFalse(phone.isMicrophoneMuted)
        // The call ended while the app was gone.
        phone.isInCall = false
        phone.isMicrophoneMuted = true
        phone.hasSilencedMicrophone = true
        Rig(phone).at(CallPhase.Idle)
        assertFalse(phone.isMicrophoneMuted)
    }

    @Test
    fun `a microphone somebody else silenced is left alone`() {
        val rig = Rig()
        rig.at(CallPhase.OffHook)
        rig.phone.isMicrophoneMuted = true
        rig.at(CallPhase.Idle)
        assertTrue(rig.phone.isMicrophoneMuted)
    }

    @Test
    fun `it is told once, and only while a call is up`() {
        val rig = Rig()
        rig.at(CallPhase.Ringing)
        assertEquals(emptyList<CallControls>(), rig.pushed)
        assertEquals(CallControls.NONE, rig.bridge.controls())
        rig.at(CallPhase.OffHook)
        rig.at(CallPhase.OffHook)
        assertEquals(1, rig.pushed.size)
        rig.phone.isMicrophoneMuted = true
        rig.bridge.changed()
        assertEquals(listOf(false, true), rig.pushed.map { it.isMuted })
        rig.at(CallPhase.Idle)
        rig.at(CallPhase.OffHook)
        assertEquals("the next call is told anew", 3, rig.pushed.size)
    }

    @Test
    fun `the buttons stay until the call is over`() {
        val all = CallControls(canMute = true, canHold = true)
        val rig = Rig(allowed = true, line = Line(all))
        rig.at(CallPhase.OffHook)
        rig.line = null
        rig.bridge.changed()
        assertEquals(listOf(all), rig.pushed)
        rig.at(CallPhase.Idle)
        rig.at(CallPhase.OffHook)
        assertEquals(CallControls(canMute = true), rig.pushed.last())
    }

    @Test
    fun `nothing works while calls are switched off on the phone`() {
        val rig = Rig().apply { isEnabled = false }
        val e = assertThrows(DeviceException::class.java) { rig.bridge.run(CallCommand.Mute(true)) }
        assertEquals(Rpc.STATUS_FORBIDDEN, e.status)
        assertFalse(rig.phone.isMicrophoneMuted)
    }
}
