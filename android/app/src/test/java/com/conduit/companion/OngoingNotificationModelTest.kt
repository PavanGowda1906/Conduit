package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class OngoingNotificationModelTest {
    private fun state(
        ringing: Boolean = false, camera: Boolean = false, paused: Boolean = false, connected: Boolean = true,
        failing: Boolean = false, paired: Boolean = true,
    ) = OngoingNotificationModel.select(ringing, camera, paused, connected, failing, paired)

    @Test
    fun itSaysWhetherTheComputerIsConnected() {
        val (on, onActions) = state()
        assertEquals("Connected to Studio-Laptop" to null, OngoingNotificationModel.lines(on, "Studio-Laptop", null))
        assertEquals(listOf(OngoingAction.SendClipboard), onActions)
        val (away, awayActions) = state(connected = false)
        assertEquals("Waiting for Studio-Laptop" to null, OngoingNotificationModel.lines(away, "Studio-Laptop", null))
        assertEquals("nothing can be sent to a computer that isn't there", emptyList<OngoingAction>(), awayActions)
        assertEquals("Waiting for your computer", OngoingNotificationModel.lines(away, null, null).first)
        assertEquals(OngoingText.Unpaired, state(connected = false, paired = false).first)
    }

    @Test
    fun aPauseSaysHowToEndIt() {
        val (text, actions) = state(paused = true, connected = false)
        assertEquals(listOf(OngoingAction.Reconnect), actions)
        assertEquals(
            "Paused. Tap to open Conduit" to "Studio-Laptop can reconnect in 9 min",
            OngoingNotificationModel.lines(text, "Studio-Laptop", 9),
        )
        assertEquals("Your computer can't connect until you tap Reconnect", OngoingNotificationModel.lines(text, null, null).second)
    }

    @Test
    fun activeCameraIsShownWithAStopCameraAction() {
        val (text, actions) = state(camera = true, paused = true)
        assertEquals(OngoingText.Camera, text)
        assertEquals(listOf(OngoingAction.StopCamera, OngoingAction.Reconnect), actions)
        assertTrue(OngoingNotificationModel.lines(text, null, null).second!!.contains("camera"))
    }

    @Test
    fun ringingOutranksCameraTextButKeepsStopCameraWithinThreeActions() {
        val (text, actions) = state(ringing = true, camera = true)
        assertEquals("Ringing this phone", OngoingNotificationModel.lines(text, null, null).first)
        assertEquals(listOf(OngoingAction.StopRinging, OngoingAction.StopCamera, OngoingAction.SendClipboard), actions)
    }

    @Test
    fun stoppedCameraDropsTheRowAndAction() {
        val (text, actions) = state()
        assertFalse(OngoingAction.StopCamera in actions)
        assertFalse(text == OngoingText.Camera)
        assertNull(OngoingNotificationModel.lines(text, null, null).second)
    }

    @Test
    fun aFailingBindIsShownInsteadOfWaiting() {
        // R-55: the listener is down, so "waiting" would be false.
        assertEquals(OngoingText.BindFailing, state(connected = false, failing = true).first)
        assertEquals(OngoingText.Paused, state(connected = false, paused = true, failing = true).first)
    }
}
