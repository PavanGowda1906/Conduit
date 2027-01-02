package com.conduit.companion

import android.content.Context
import com.conduit.companion.ui.PairState

/** Why nothing can be sent to the computer now, and what to do about it. */
object NotConnected {
    fun text(pairing: PairState, off: Boolean, paused: Boolean, computer: String?): String = when {
        pairing == PairState.Unpaired -> "Pair with your computer first, in Conduit"
        off -> "Conduit is off. Open it and turn it on"
        paused -> "You disconnected ${computer ?: "your computer"}. Tap Reconnect in Conduit"
        // Also while the pairing isn't read yet: never tell somebody with a paired computer to pair.
        else -> "${computer ?: "Your computer"} isn't reachable. Open Conduit there"
    }

    fun text(context: Context): String {
        val pairing = PairingSessionManager.currentSnapshot()
        return text(
            PairState.of(pairing.loaded, pairing.isPaired), off = !CompanionService.isRunning,
            paused = CompanionPrefs.pause(context).current() != PauseState.None, computer = pairing.deviceName,
        )
    }
}
