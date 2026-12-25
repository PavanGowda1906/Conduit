package com.conduit.companion.remotepc

import com.conduit.companion.remotepc.RemotePcWire.Caps
import com.conduit.companion.remotepc.RemotePcWire.Event
import com.conduit.companion.remotepc.RemotePcWire.Media
import com.conduit.companion.remotepc.RemotePcWire.Mods
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemotePcKeyboardTest {
    private val mac = RemotePcKeyboard.of(Caps.KEYBOARD or Caps.MAC_KEYS)
    private val pc = RemotePcKeyboard.of(Caps.KEYBOARD)

    @Test
    fun `the keys carry the names of the computer`() {
        assertEquals(listOf("Ctrl", "Alt", "Shift", "Super"), pc.modifiers.map { it.label })
        assertEquals(listOf("Ctrl", "Opt", "Cmd", "Shift"), mac.modifiers.map { it.label })
        // The Mac turns Ctrl into Command and Super into Control.
        assertEquals(Mods.CTRL, mac.modifiers.single { it.label == "Cmd" }.bit)
        assertEquals(Mods.SUPER, mac.modifiers.single { it.label == "Ctrl" }.bit)
        assertEquals("Spotlight", mac.launcher.first)
    }

    @Test
    fun `shortcuts send the same to both`() {
        assertEquals(pc.shortcuts.map { it.key }, mac.shortcuts.map { it.key })
        assertEquals(Event.Key(Keys.C, mods = Mods.CTRL), mac.shortcuts.single { it.label == "Copy" }.key)
        assertTrue(mac.shortcuts.any { it.label == "Quit app" } && pc.shortcuts.any { it.label == "Close app" })
        assertEquals(12, pc.shortcuts.size)
    }

    @Test
    fun `a Mac gets no key it does not have`() {
        assertFalse(Media.Stop in mac.media)
        assertEquals(Media.entries.toList(), pc.media)
    }
}
