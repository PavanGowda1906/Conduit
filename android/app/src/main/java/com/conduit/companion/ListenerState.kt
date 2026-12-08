package com.conduit.companion

import java.util.concurrent.atomic.AtomicReference

/** What the `:27777` listener is doing (R-55). */
sealed interface ListenerState {
    data object Stopped : ListenerState
    data object Loopback : ListenerState
    data object Lan : ListenerState

    /** Binding keeps failing; the port is closed although the service runs. */
    data class BindFailing(val attempts: Int) : ListenerState
}

/**
 * R-55: one immutable [ListenerState], written only by the accept loop that currently owns it.
 * A new loop [claim]s it; anything a previous (destroyed) service's loop publishes afterwards,
 * such as its trailing "stopped", is ignored. Changes announce themselves through
 * [CompanionLiveState].
 */
class ListenerStatus {
    private val ref = AtomicReference<Pair<Any?, ListenerState>>(null to ListenerState.Stopped)

    val state: ListenerState get() = ref.get().second

    val isLanListening: Boolean get() = state == ListenerState.Lan

    /** [owner] becomes the only writer, starting from [ListenerState.Stopped]. */
    fun claim(owner: Any) {
        val prev = ref.getAndSet(owner to ListenerState.Stopped)
        if (prev.second != ListenerState.Stopped) CompanionLiveState.changed()
    }

    /** Publishes [next] if [owner] still owns the status; false when it was ignored. */
    fun publish(owner: Any, next: ListenerState): Boolean {
        while (true) {
            val cur = ref.get()
            if (cur.first !== owner) return false
            if (cur.second == next) return true
            if (ref.compareAndSet(cur, owner to next)) {
                CompanionLiveState.changed()
                return true
            }
        }
    }
}
