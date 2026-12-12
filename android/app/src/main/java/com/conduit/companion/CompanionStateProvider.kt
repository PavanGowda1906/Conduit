package com.conduit.companion

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Binder

/**
 * Lets the Mac ask, over adb, whether the phone's user turned Conduit off or paused the Mac
 * before it tries `am start-foreground-service`:
 * `adb shell content query --uri content://com.conduit.companion.state/state` → `state=on|paused|off`.
 *
 * Read access requires `android.permission.DUMP`, which only the adb shell (and the system)
 * holds, so other apps cannot read it. It exposes nothing but this one word, and (path
 * `usb_pair`, shell or root callers only) the zero-click USB pairing window ([UsbPairing]).
 */
class CompanionStateProvider : ContentProvider() {
    override fun onCreate(): Boolean = true

    override fun query(
        uri: Uri,
        projection: Array<out String>?,
        selection: String?,
        selectionArgs: Array<out String>?,
        sortOrder: String?,
    ): Cursor {
        val ctx = context ?: return MatrixCursor(arrayOf(COLUMN))
        if (uri.lastPathSegment == UsbPairing.PATH) return usbPair(ctx)
        val state = when {
            CompanionPrefs.isUserDisabled(ctx) -> "off"
            CompanionPrefs.loadPaused(ctx) -> "paused"
            else -> "on"
        }
        return MatrixCursor(arrayOf(COLUMN)).apply { addRow(arrayOf(state)) }
    }

    /** `Row: 0 uri=conduit://pair?...` or `Row: 0 error=off|paused|denied|busy` ([UsbPairing]). */
    private fun usbPair(ctx: android.content.Context): Cursor {
        val decision = UsbPairing.decide(
            callingUid = Binder.getCallingUid(),
            userDisabled = CompanionPrefs.isUserDisabled(ctx),
            paused = CompanionPrefs.loadPaused(ctx),
        )
        if (decision is UsbPairing.Decision.Refuse) return errorRow(decision.reason)
        // The window binds a socket and starts its thread: no Keystore work, safe on this thread.
        val identity = Binder.clearCallingIdentity()
        val pairUri = try {
            PairingSessionManager.startUsbPairing(ctx)
        } finally {
            Binder.restoreCallingIdentity(identity)
        }
        return if (pairUri == null) errorRow("busy") else MatrixCursor(arrayOf("uri")).apply { addRow(arrayOf(pairUri)) }
    }

    private fun errorRow(reason: String): Cursor = MatrixCursor(arrayOf("error")).apply { addRow(arrayOf(reason)) }

    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val COLUMN = "state"
    }
}
