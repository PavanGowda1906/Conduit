package com.conduit.companion.ui

import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import com.conduit.companion.MediaKind
import com.conduit.companion.PhoneSurface
import kotlinx.coroutines.delay

/** What a tap on a [SurfaceTile] does. */
internal sealed interface SurfaceTap {
    /** Asks the computer to open or close it. */
    data class Ask(val on: Boolean) : SurfaceTap
    data object StopCameraHere : SurfaceTap
    data object AllowCamera : SurfaceTap
    /** Nothing can be done from here now: says why. */
    data class Explain(val message: String) : SurfaceTap
}

internal data class SurfaceTile(val subtitle: String, val live: Boolean, val enabled: Boolean, val tap: SurfaceTap)

/** The tile of [surface]; [asked] is what the user just asked for and the computer has not done yet. */
internal fun surfaceTile(status: CompanionStatus, surface: PhoneSurface, asked: Boolean?): SurfaceTile {
    val here = when (surface) {
        PhoneSurface.Mirror -> status.media == MediaKind.Mirror
        PhoneSurface.Camera -> status.media == MediaKind.Camera
        PhoneSurface.PcMode -> false
    }
    val state = status.surfaces?.takeIf { status.connected }
    val live = here || state?.running?.contains(surface) == true
    val subtitle = when {
        asked == true && !live -> "Starting…"
        asked == false && live -> "Stopping…"
        live -> "On · tap to stop"
        surface == PhoneSurface.Mirror -> "Show this screen there"
        surface == PhoneSurface.PcMode -> "Desktop on the big screen"
        else -> "Show it on the computer"
    }
    val tap = when {
        live && surface == PhoneSurface.Camera && here -> SurfaceTap.StopCameraHere
        live && state != null -> SurfaceTap.Ask(false)
        live -> SurfaceTap.Explain("Stop it from Android's screen-share chip or on the computer.")
        !status.connected -> SurfaceTap.Explain("Connect to your computer first.")
        state == null -> SurfaceTap.Explain("Update Conduit on your computer to start this from the phone.")
        surface !in state.can -> SurfaceTap.Explain(state.why.ifEmpty { "Your computer can't start this right now." })
        surface == PhoneSurface.Camera && !status.granted(AccessId.Camera) -> SurfaceTap.AllowCamera
        else -> SurfaceTap.Ask(true)
    }
    return SurfaceTile(subtitle, live, enabled = live || tap !is SurfaceTap.Explain, tap)
}

/**
 * After a request the tile takes no other for a moment, even when it was done at once: the computer
 * leaves out a second one that comes within a second ([HOLD_MS] is a little more), and the tile would
 * wait for it in vain.
 */
internal class RequestHold(private val clockMs: () -> Long) {
    private var until: Long? = null

    /** Whether a request may go out now. */
    fun take(): Boolean {
        val now = clockMs()
        if (until?.let { now < it } == true) return false
        until = now + HOLD_MS
        return true
    }

    companion object {
        const val HOLD_MS = 1_500L
    }
}

/** Starts and stops [surface] on the connected computer, and shows whether it runs there. */
@Composable
internal fun SurfaceCard(
    title: String, icon: String, surface: PhoneSurface, status: CompanionStatus, actions: CompanionActions, modifier: Modifier,
) {
    val feedback = LocalFeedback.current
    var asked by remember { mutableStateOf<Boolean?>(null) }
    val hold = remember { RequestHold(SystemClock::elapsedRealtime) }
    val tile = surfaceTile(status, surface, asked)
    LaunchedEffect(asked, tile.live) {
        val want = asked ?: return@LaunchedEffect
        if (tile.live != want) {
            delay(ANSWER_MS)
            feedback.showHint("Your computer didn't ${if (want) "start" else "stop"} it. Open Conduit there to see why.")
        }
        asked = null
    }
    val act = {
        when (val tap = tile.tap) {
            is SurfaceTap.Ask -> if (asked == null && hold.take()) {
                asked = tap.on
                actions.showOnComputer(surface, tap.on)
            }
            SurfaceTap.StopCameraHere -> actions.stopCamera()
            SurfaceTap.AllowCamera -> actions.openAccess(AccessId.Camera)
            is SurfaceTap.Explain -> feedback.showHint(tap.message)
        }
    }
    ActionCard(title, tile.subtitle, icon, modifier, enabled = tile.enabled, live = tile.live, onDisabledClick = act, onClick = act)
}

/** The computer says what it does within a moment; starting itself may take longer. */
private const val ANSWER_MS = 8_000L
