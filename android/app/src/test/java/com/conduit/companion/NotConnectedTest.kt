package com.conduit.companion

import com.conduit.companion.remotepc.controlsAppear
import com.conduit.companion.ui.PairState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class NotConnectedTest {
    @Test
    fun itSaysWhatIsWrongAndWhatToDo() {
        fun say(p: PairState, off: Boolean = false, paused: Boolean = false, name: String? = "Studio-Laptop") = NotConnected.text(p, off, paused, name)
        assertEquals("Pair with your computer first, in Conduit", say(PairState.Unpaired, off = true))
        assertEquals("Conduit is off. Open it and turn it on", say(PairState.Paired, off = true, paused = true))
        assertEquals("You disconnected Studio-Laptop. Tap Reconnect in Conduit", say(PairState.Paired, paused = true))
        assertEquals("Studio-Laptop isn't reachable. Open Conduit there", say(PairState.Paired))
        assertEquals("Your computer isn't reachable. Open Conduit there", say(PairState.Paired, name = null))
        assertFalse("the page waits for the computer, not for its yes", controlsAppear(connected = false).contains("allows"))
        assertFalse("not read yet is not unpaired", say(PairState.Loading, name = null).contains("Pair"))
    }
}
