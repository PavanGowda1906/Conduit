package com.conduit.companion.ui

/** Spoken labels for controls whose visible content is an icon or animated glyphs (R-74). Pure. */
object A11yText {
    /** "1 minute 5 seconds left" for the pairing window countdown. */
    fun countdown(remainingSeconds: Int): String {
        val s = remainingSeconds.coerceAtLeast(0)
        val m = s / 60
        val r = s % 60
        val minutes = if (m == 1) "1 minute" else "$m minutes"
        val seconds = if (r == 1) "1 second" else "$r seconds"
        return when {
            m == 0 -> "$seconds left"
            r == 0 -> "$minutes left"
            else -> "$minutes $seconds left"
        }
    }

    fun torch(on: Boolean): String = if (on) "Turn flashlight off" else "Turn flashlight on"

    /** A nav tab's name, with its attention badge when there is one. */
    fun navItem(label: String, badge: Int): String = when {
        badge <= 0 -> label
        badge == 1 -> "$label, 1 item needs attention"
        else -> "$label, $badge items need attention"
    }
}

/** UI strings built from the protocol constants they state, so they cannot drift (R-83). */
object UiText {
    fun pairingLocked(): String =
        "Pairing stopped after ${com.conduit.companion.PairingProtocol.MAX_FAILED_ATTEMPTS} wrong tries. Get a new code and try again."

    fun pairingExpired(): String =
        "This code has expired after ${com.conduit.companion.PairingProtocol.TTL_MS / 1000} seconds. Get a new one and try again."

    /** The security code read out digit by digit (R-74), e.g. "Security code 1 2 3, 4 5 6". */
    fun sasCode(code: String): String {
        val digits = code.chunked(3).joinToString(", ") { it.toList().joinToString(" ") }
        return "Security code $digits"
    }
}
