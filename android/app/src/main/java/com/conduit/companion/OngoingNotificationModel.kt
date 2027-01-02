package com.conduit.companion

/** What the companion's ongoing notification tells. */
enum class OngoingText { Ringing, Camera, Paused, BindFailing, Connected, Waiting, Unpaired }

/** Actions on the ongoing notification, in display order (Android shows at most three). */
enum class OngoingAction { StopRinging, StopCamera, Reconnect, SendClipboard }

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
        connected: Boolean,
        bindFailing: Boolean = false,
        paired: Boolean = true,
    ): Pair<OngoingText, List<OngoingAction>> {
        val text = when {
            ringing -> OngoingText.Ringing
            cameraActive -> OngoingText.Camera
            paused -> OngoingText.Paused
            connected -> OngoingText.Connected
            // R-55: never "waiting" while the port is closed.
            bindFailing -> OngoingText.BindFailing
            paired -> OngoingText.Waiting
            else -> OngoingText.Unpaired
        }
        val actions = buildList {
            if (ringing) add(OngoingAction.StopRinging)
            if (cameraActive) add(OngoingAction.StopCamera)
            if (paused) add(OngoingAction.Reconnect) else if (connected) add(OngoingAction.SendClipboard)
        }
        return text to actions
    }

    /** The title says how things stand, the line below what that means or what to do. [minutes]: until a timed pause ends. */
    fun lines(text: OngoingText, computer: String?, minutes: Int?): Pair<String, String?> {
        val name = computer ?: "your computer"
        val start = computer ?: "Your computer"
        return when (text) {
            OngoingText.Ringing -> "Ringing this phone" to "$start is ringing it"
            OngoingText.Camera -> "Connected to $name" to "It is using this phone's camera"
            OngoingText.Paused -> "Paused. Tap to open Conduit" to
                if (minutes != null) "$start can reconnect in $minutes min" else "$start can't connect until you tap Reconnect"
            OngoingText.BindFailing -> "$start can't connect yet" to "Trying again. If this stays, restart this phone."
            OngoingText.Connected -> "Connected to $name" to null
            OngoingText.Waiting -> "Waiting for $name" to null
            OngoingText.Unpaired -> "Waiting for your computer" to "Tap to pair with it"
        }
    }
}
