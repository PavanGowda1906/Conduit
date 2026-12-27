package com.conduit.companion.remotepc

import com.conduit.companion.remotepc.RemotePcWire.Caps
import com.conduit.companion.remotepc.RemotePcWire.Event
import com.conduit.companion.remotepc.RemotePcWire.Media
import com.conduit.companion.remotepc.RemotePcWire.Mods

/**
 * What the keys are called on the computer at the other end. A Mac reads Ctrl as Command and Super as Control
 * ([Caps.MAC_KEYS]), so what is sent stays the same and only the names differ. Pure JVM.
 */
class RemotePcKeyboard private constructor(val isMac: Boolean) {
    data class Modifier(val label: String, val bit: Int)
    data class Shortcut(val label: String, val key: Event.Key)

    val modifiers: List<Modifier> =
        if (isMac) listOf(Modifier("Ctrl", Mods.SUPER), Modifier("Opt", Mods.ALT), Modifier("Cmd", Mods.CTRL), Modifier("Shift", Mods.SHIFT))
        else listOf(Modifier("Ctrl", Mods.CTRL), Modifier("Alt", Mods.ALT), Modifier("Shift", Mods.SHIFT), Modifier("Super", Mods.SUPER))

    val shortcuts: List<Shortcut> = listOf(
        shortcut("Copy", Keys.C, Mods.CTRL),
        shortcut("Paste", Keys.V, Mods.CTRL),
        shortcut("Cut", Keys.X, Mods.CTRL),
        shortcut("Undo", Keys.Z, Mods.CTRL),
        shortcut("Redo", Keys.Z, Mods.CTRL or Mods.SHIFT),
        shortcut("Select all", Keys.A, Mods.CTRL),
        shortcut("Save", Keys.S, Mods.CTRL),
        shortcut("Find", Keys.F, Mods.CTRL),
        shortcut("New tab", Keys.T, Mods.CTRL),
        shortcut("Close tab", Keys.W, Mods.CTRL),
        shortcut("Switch app", Keys.TAB, Mods.ALT),
        shortcut(if (isMac) "Quit app" else "Close app", Keys.function(4), Mods.ALT),
    )

    /** The key that opens the launcher, and its name to a screen reader. */
    val launcher: Pair<String, String> = if (isMac) "Spotlight" to "Spotlight search" else "Super" to "Super key"
    val printScreen: String = if (isMac) "Screenshot" else "PrtSc"
    val enter: String = if (isMac) "Return" else "Enter"

    /** Keynote starts with Option Command P; most others with F5. */
    val startPresentation: Event.Key = if (isMac) Event.Key(P, mods = Mods.CTRL or Mods.ALT) else Event.Key(Keys.F5)

    /** A Mac has no Stop key. */
    val media: List<Media> = Media.entries.filter { !isMac || it != Media.Stop }

    /** A Mac sends a picture only when something changed; the others take a screenshot each time. */
    val viewFps: Int = if (isMac) 12 else 4

    companion object {
        private const val P = 25
        private val mac = RemotePcKeyboard(true)
        private val pc = RemotePcKeyboard(false)

        fun of(caps: Int): RemotePcKeyboard = if (caps and Caps.MAC_KEYS != 0) mac else pc

        private fun shortcut(label: String, code: Int, mods: Int) = Shortcut(label, Event.Key(code, mods = mods))
    }
}
