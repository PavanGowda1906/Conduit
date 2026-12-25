package com.conduit.companion

/** Main line of the companion's ongoing notification. */
enum class OngoingText { Ringing, Camera, Paused, BindFailing, Wireless, Usb }

/** Actions on the ongoing notification, in display order (Android shows at most three). */
enum class OngoingAction { StopRinging, StopCamera, Reconnect, SendClipboard }

data class OngoingNotificationContent(val ringingTitle: Boolean, val text: OngoingText, val actions: List<OngoingAction>)

/**
 * Pure selection of the ongoing notification's content. An active wireless camera stream is
 * always visible with a "Stop camera" action (F-27); only the Find My Phone alarm outranks it
 * in the text line, and even then the Stop camera action stays.
 */
object OngoingNotificationModel {
    fun select(
        ringing: Boolean,
        cameraActive: Boolean,
        paused: Boolean,
        lanListening: Boolean,
        bindFailing: Boolean = false,
    ): OngoingNotificationContent {
        val text = when {
            ringing -> OngoingText.Ringing
            cameraActive -> OngoingText.Camera
            paused -> OngoingText.Paused
            // R-55: never "waiting for your Mac" while the port is closed.
            bindFailing -> OngoingText.BindFailing
            lanListening -> OngoingText.Wireless
            else -> OngoingText.Usb
        }
        val actions = buildList {
            if (ringing) add(OngoingAction.StopRinging)
            if (cameraActive) add(OngoingAction.StopCamera)
            // Nothing can be sent while the computer is kept out.
            add(if (paused) OngoingAction.Reconnect else OngoingAction.SendClipboard)
        }
        return OngoingNotificationContent(ringingTitle = ringing, text = text, actions = actions)
    }
}
