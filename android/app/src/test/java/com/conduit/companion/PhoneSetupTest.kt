package com.conduit.companion

import com.conduit.companion.PhoneSetup.InstallSource
import com.conduit.companion.PhoneSetup.RestrictedState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PhoneSetupTest {
    @Test
    fun adbInstallsAreNotSideloads() {
        assertEquals(InstallSource.Usb, PhoneSetup.classifyInstaller(null))
        assertEquals(InstallSource.Usb, PhoneSetup.classifyInstaller("com.android.shell"))
        assertEquals(InstallSource.Store, PhoneSetup.classifyInstaller("com.android.vending"))
        assertEquals(InstallSource.Sideloaded, PhoneSetup.classifyInstaller("com.android.chrome"))
        assertEquals(InstallSource.Sideloaded, PhoneSetup.classifyInstaller("com.android.documentsui"))
        assertEquals(InstallSource.Unknown, PhoneSetup.classifyInstaller(null, known = false))
    }

    @Test
    fun restrictedStateNeverGuessesAllowed() {
        assertEquals(RestrictedState.Allowed, PhoneSetup.restrictedFromMode(0, InstallSource.Sideloaded))
        assertEquals(RestrictedState.Blocked, PhoneSetup.restrictedFromMode(2, InstallSource.Usb))
        assertEquals(RestrictedState.Blocked, PhoneSetup.restrictedFromMode(3, InstallSource.Sideloaded))
        assertEquals(RestrictedState.Unknown, PhoneSetup.restrictedFromMode(3, InstallSource.Usb))
        assertEquals(RestrictedState.Unknown, PhoneSetup.restrictedFromMode(null, InstallSource.Sideloaded))
    }

    @Test
    fun componentsMatchTheManifestClasses() {
        assertEquals(
            "${PhoneSetup.PACKAGE}/${NotificationRelayService::class.java.name}",
            PhoneSetup.NOTIFICATION_LISTENER,
        )
        assertEquals(
            "${PhoneSetup.PACKAGE}/${ConduitInputAccessibilityService::class.java.name}",
            PhoneSetup.ACCESSIBILITY_SERVICE,
        )
    }

    @Test
    fun grantsAreShellArgvForThisPackageOnly() {
        val ids = PhoneSetup.ADB_GRANTS.map { it.id }
        assertEquals(ids.size, ids.toSet().size)
        assertTrue("notification_listener" in ids)
        assertTrue("restricted_settings" in ids)
        PhoneSetup.ADB_GRANTS.forEach { g ->
            assertTrue(g.id, g.command.joinToString(" ").contains(PhoneSetup.PACKAGE))
            // Argument vectors, never a pre-joined shell string.
            g.command.forEach { assertFalse(g.id, it.contains(';') || it.contains('&') || it.contains('|')) }
            assertTrue(g.display("SERIAL").startsWith("adb -s SERIAL shell "))
        }
        // Opt-in features (call state, remote input) are never granted by default.
        assertTrue(PhoneSetup.ADB_GRANTS.first { it.id == "accessibility_input" }.optIn)
        assertTrue(PhoneSetup.ADB_GRANTS.first { it.id == "phone_state" }.optIn)
        assertFalse(PhoneSetup.ADB_GRANTS.first { it.id == "notification_listener" }.optIn)
    }
}
