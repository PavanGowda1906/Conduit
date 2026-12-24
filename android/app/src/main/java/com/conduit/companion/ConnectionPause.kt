package com.conduit.companion

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/*
 * "Disconnect" on the phone: for a while the computer is answered with "paused", then it may
 * connect again by itself. The decisions are pure (ConnectionPauseTest); CompanionPrefs stores
 * them and CompanionService acts on them.
 */

/** The three clocks a pause is measured with. [boot] is `Settings.Global.BOOT_COUNT`, null when Android hides it. */
data class PauseNow(val elapsedMs: Long, val wallMs: Long, val boot: Int?)

/** "At this moment [leftMs] were left." */
data class PauseAnchor(val leftMs: Long, val at: PauseNow)

object PauseClock {
    /** How long "Disconnect" keeps the computer out. */
    const val DURATION_MS = 10 * 60_000L
    private const val MINUTE_MS = 60_000L

    fun start(now: PauseNow) = PauseAnchor(DURATION_MS, now)

    /**
     * What is left of the pause. Within one boot only the monotonic clock counts, so setting the
     * phone's clock changes nothing. After a restart that clock began again at zero: the wall clock
     * says how long the restart took, and the time since boot is the least that can have passed.
     * Wherever the clocks contradict each other the pause ends, so it is never longer than meant.
     */
    fun leftMs(anchor: PauseAnchor, now: PauseNow): Long {
        val left = anchor.leftMs.coerceIn(0, DURATION_MS)
        val ran = now.elapsedMs - anchor.at.elapsedMs
        val sameBoot = if (anchor.at.boot != null && now.boot != null) anchor.at.boot == now.boot else null
        val passed = when {
            sameBoot == true -> if (ran >= 0) ran else return 0
            else -> {
                val byWall = now.wallMs - anchor.at.wallMs
                if (byWall < 0) return 0
                // Unknown boot count: a clock that went on may still belong to the same boot.
                val atLeast = if (sameBoot == null && ran >= 0) ran else now.elapsedMs
                maxOf(byWall, atLeast)
            }
        }
        return (left - passed).coerceIn(0, left)
    }

    /** Whole minutes for the screens, rounded up: never 0 while the pause lasts. */
    fun minutesLeft(leftMs: Long): Int = ((leftMs + MINUTE_MS - 1) / MINUTE_MS).toInt()

    /** When [minutesLeft] changes next (or the pause ends). */
    fun nextChangeMs(leftMs: Long): Long = (leftMs - 1).coerceAtLeast(0) % MINUTE_MS + 1
}

sealed interface PauseState {
    data object None : PauseState

    /** The computer may come back by itself after this time. */
    data class Timed(val anchor: PauseAnchor) : PauseState

    /** "Stay disconnected": until the user reconnects on the phone. */
    data object UntilResumed : PauseState
}

/** Where a [ConnectionPause] is kept; faked in JVM tests. */
interface PauseStore {
    fun load(): PauseState
    fun save(state: PauseState)
}

/** The current pause. Thread-safe: the accept thread, the UI's reader and the main thread ask it. */
class ConnectionPause(private val store: PauseStore, private val now: () -> PauseNow) {
    private var state: PauseState? = null

    @Synchronized
    fun pauseForAWhile() = set(PauseState.Timed(PauseClock.start(now())))

    @Synchronized
    fun pauseUntilResumed() = set(PauseState.UntilResumed)

    @Synchronized
    fun resume() = set(PauseState.None)

    /** The state right now; a pause whose time is up is over, and forgotten on disk too. */
    @Synchronized
    fun current(): PauseState {
        val s = state ?: store.load().also { state = it }
        if (s !is PauseState.Timed) return s
        val t = now()
        val left = PauseClock.leftMs(s.anchor, t)
        if (left <= 0) return PauseState.None.also(::set)
        // Restarted since: measure on with this boot's own clock.
        if (s.anchor.at.boot != t.boot || t.elapsedMs < s.anchor.at.elapsedMs) set(PauseState.Timed(PauseAnchor(left, t)))
        return PauseState.Timed(PauseAnchor(left, t))
    }

    /** Writes down what is left, so a restart after a clock change can be wrong by a minute at most. */
    @Synchronized
    fun checkpoint(): PauseState = current().also { if (it is PauseState.Timed) set(it) }

    val isPaused: Boolean get() = current() != PauseState.None

    private fun set(next: PauseState) {
        state = next
        store.save(next)
    }
}

/**
 * "Reconnect" on the ongoing notification. Not exported, unlike [CompanionService], which adb may
 * start: only the user ends a pause early, not the computer.
 */
class ReconnectReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        if (intent?.action == ACTION_RECONNECT) CompanionService.resumeConnections(context)
    }

    companion object {
        const val ACTION_RECONNECT = "com.conduit.companion.action.RECONNECT"
    }
}
