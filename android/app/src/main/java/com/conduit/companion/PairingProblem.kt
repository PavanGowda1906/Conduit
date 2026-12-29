package com.conduit.companion

import java.net.ConnectException

/** Why pairing with a code failed, in words that say what to do. An exception's own text is for developers and can hold addresses. */
object PairingProblem {
    const val NOT_CONDUIT = "This isn't a Conduit code."
    const val EXPIRED = "This code has expired, show a new one."
    const val UNREACHABLE = "Can't reach the computer: are both on the same Wi-Fi?"
    const val OTHER_VERSION = "Conduit on the computer is another version. Update it there and here."

    /** [direct] is why the computer couldn't be dialed, when it was then waited for over Bluetooth in vain. */
    fun of(code: String, e: Exception, direct: Exception? = null): String = when {
        (e as? AuthException)?.code == PairingProtocol.ERR_BAD_VERSION -> OTHER_VERSION
        !isConduitCode(code) -> NOT_CONDUIT
        e is AuthException -> EXPIRED
        // The computer is there but takes no pairing any more.
        ((direct ?: e) as? ConnectException)?.message?.contains("refused", ignoreCase = true) == true -> EXPIRED
        else -> UNREACHABLE
    }

    private fun isConduitCode(code: String): Boolean = try {
        val parsed = PairingUri.parse(code)
        parsed.wipe()
        LanAccessGuard.isAllowedSource(parsed.host)
    } catch (_: Exception) {
        false
    }
}
