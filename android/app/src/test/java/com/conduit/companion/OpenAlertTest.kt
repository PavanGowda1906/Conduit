package com.conduit.companion

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OpenAlertTest {
    @Test
    fun `the phone says so when Android would drop the opening of an alert`() {
        fun may(sdk: Int, service: Boolean, front: Boolean) = NotificationRelayService.mayOpenApps(sdk, service, front)
        assertTrue("Android 9 has no such rule", may(28, service = false, front = false))
        assertFalse(may(29, service = false, front = false))
        assertFalse(may(35, service = false, front = false))
        assertTrue("Conduit's input service runs", may(35, service = true, front = false))
        assertTrue("Conduit is on the phone's screen", may(35, service = false, front = true))
    }
}
