package com.conduit.companion

/**
 * Which scanned pairing codes [QrPairActivity] may submit (R-70). A code that failed, or whose
 * "replace pairing?" prompt was cancelled, is not submitted again from the camera until the
 * camera sees a different code or the user taps "Try again" / pairs by manual entry. Without
 * this a stale QR still in frame is retried every decode tick and burns the Mac's three-attempt
 * pairing window in under a second. Main thread only.
 */
class QrSubmitGate {
    var blockedUri: String? = null
        private set

    /** A code the camera decoded: false while it is the remembered failed one. */
    fun admitFromCamera(uri: String): Boolean {
        if (uri == blockedUri) return false
        // A different code clears the memory: the user moved on to a new QR.
        blockedUri = null
        return true
    }

    /** The attempt with [uri] failed or was cancelled. */
    fun block(uri: String) {
        blockedUri = uri
    }

    /** "Try again" or manual entry: the user asked for this explicitly. */
    fun reset() {
        blockedUri = null
    }

    val hasBlocked: Boolean get() = blockedUri != null
}

/** F-01 (phone side): when a scanned code may replace a stored pairing. */
object PairingReplacePolicy {
    /**
     * True when the user must confirm before contacting the Mac: a pairing is stored and the user
     * has not confirmed yet. First-time pairing (nothing stored) never asks.
     */
    fun needsConfirmation(hasStoredPairing: Boolean, confirmed: Boolean): Boolean =
        hasStoredPairing && !confirmed

    /**
     * Runs [pairAndSave] (contact the Mac, then save) only when allowed; returns null without
     * touching the Mac or the store when the user must confirm first. [hasStoredPairing] reads
     * the store, so call this off the main thread.
     */
    fun <T : Any> pairIfAllowed(hasStoredPairing: () -> Boolean, confirmed: Boolean, pairAndSave: () -> T): T? {
        // A confirmed replace skips the store read entirely.
        if (!confirmed && needsConfirmation(hasStoredPairing(), confirmed)) return null
        return pairAndSave()
    }
}
