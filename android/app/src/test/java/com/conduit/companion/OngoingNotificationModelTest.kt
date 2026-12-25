package com.conduit.companion

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OngoingNotificationModelTest {
    @Test
    fun idleShowsTransportTextAndOnlySendClipboard() {
        val usb = OngoingNotificationModel.select(ringing = false, cameraActive = false, paused = false, lanListening = false)
        assertEquals(OngoingText.Usb, usb.text)
        assertFalse(usb.ringingTitle)
        assertEquals(listOf(OngoingAction.SendClipboard), usb.actions)
        assertEquals(OngoingText.Wireless, OngoingNotificationModel.select(false, false, paused = false, lanListening = true).text)
        assertEquals(OngoingText.Paused, OngoingNotificationModel.select(false, false, paused = true, lanListening = true).text)
    }

    @Test
    fun activeCameraIsShownWithAStopCameraAction() {
        val c = OngoingNotificationModel.select(ringing = false, cameraActive = true, paused = true, lanListening = true)
        assertEquals(OngoingText.Camera, c.text)
        assertEquals(listOf(OngoingAction.StopCamera, OngoingAction.Reconnect), c.actions)
    }

    @Test
    fun ringingOutranksCameraTextButKeepsStopCameraWithinThreeActions() {
        val c = OngoingNotificationModel.select(ringing = true, cameraActive = true, paused = false, lanListening = false)
        assertTrue(c.ringingTitle)
        assertEquals(OngoingText.Ringing, c.text)
        assertEquals(listOf(OngoingAction.StopRinging, OngoingAction.StopCamera, OngoingAction.SendClipboard), c.actions)
        assertTrue(c.actions.size <= 3)
    }

    @Test
    fun stoppedCameraDropsTheRowAndAction() {
        val c = OngoingNotificationModel.select(ringing = false, cameraActive = false, paused = false, lanListening = true)
        assertFalse(OngoingAction.StopCamera in c.actions)
        assertFalse(c.text == OngoingText.Camera)
    }

    @Test
    fun aPausedRowOffersReconnectInsteadOfTheClipboard() {
        val c = OngoingNotificationModel.select(ringing = false, cameraActive = false, paused = true, lanListening = true)
        assertEquals(listOf(OngoingAction.Reconnect), c.actions)
    }

    @Test
    fun aFailingBindIsShownInsteadOfWaiting() {
        // R-55: the listener is down, so "waiting for your Mac" would be false.
        assertEquals(OngoingText.BindFailing, OngoingNotificationModel.select(false, false, paused = false, lanListening = false, bindFailing = true).text)
        assertEquals(OngoingText.Paused, OngoingNotificationModel.select(false, false, paused = true, lanListening = false, bindFailing = true).text)
    }
}
