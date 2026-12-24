package com.conduit.companion.ui

import com.conduit.companion.MediaKind
import com.conduit.companion.PhoneSetup
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The computer-neutral home screen and the Setup screen's pure parts. */
class CompanionRedesignTest {
    private fun status(
        link: LinkState = LinkState.Waiting,
        name: String? = null,
        pair: PairState = PairState.Paired,
        ringing: Boolean = false,
        media: MediaKind? = null,
    ) = CompanionStatus(
        link = link, lanListening = false, wirelessEnabled = false, pairState = pair, peerId = null,
        computerName = name, pairing = null, pairingError = null, localIps = emptyList(), callAwareness = false,
        hasTelephony = true, access = emptyList(), ringing = ringing, media = media,
    )

    @Test
    fun heroNamesTheComputerNotAMac() {
        assertEquals("Connected to cachyos-desk", heroTitle(status(LinkState.ConnectedUsb, "cachyos-desk")))
        assertEquals("Connected to your computer", heroTitle(status(LinkState.ConnectedWifi)))
        assertEquals("cachyos-desk", heroTitle(status(name = "cachyos-desk")))
        assertEquals("Your computer", heroTitle(status()))
        assertEquals("No computer yet", heroTitle(status(pair = PairState.Unpaired)))
        LinkState.entries.forEach { link ->
            assertFalse(linkLine(status(link)).contains("Mac"))
        }
    }

    @Test
    fun liveBannerPrefersRingingThenMedia() {
        assertNull(liveActivity(status()))
        assertEquals(LiveActivity.Ringing, liveActivity(status(ringing = true, media = MediaKind.Camera)))
        assertEquals(LiveActivity.Camera, liveActivity(status(media = MediaKind.Camera)))
        assertEquals(LiveActivity.Mirror, liveActivity(status(media = MediaKind.Mirror)))
    }

    @Test
    fun restrictedSummaryReportsWhatAndroidSaid() {
        val side = status().copy(installSource = PhoneSetup.InstallSource.Sideloaded, installer = "com.android.chrome",
            restricted = PhoneSetup.RestrictedState.Blocked)
        assertTrue(restrictedSummary(side).contains("com.android.chrome"))
        assertTrue(restrictedSummary(side).contains("blocked"))
        val unknown = status()
        assertTrue(restrictedSummary(unknown).contains("doesn't report"))
    }

    @Test
    fun everyAccessItemHasSteps() {
        AccessId.entries.forEach { assertTrue(it.name, accessSteps(it).isNotEmpty()) }
        assertTrue(adbScript().contains(PhoneSetup.NOTIFICATION_LISTENER))
        assertEquals("remote_pc", CompanionRoutes.REMOTE_PC)
        assertEquals("Control PC", routeTitle(CompanionRoutes.REMOTE_PC))
    }

    @Test
    fun aTimedPauseSaysWhenTheComputerMayComeBack() {
        val timed = status(LinkState.Paused).copy(pauseMinutes = 9)
        assertEquals("Disconnected by you. Your computer can reconnect in 9 min", heroLine(timed))
        assertEquals("Paused · 9 min left", linkLine(timed))
        val stays = status(LinkState.Paused)
        assertTrue(heroLine(stays).contains("until you tap Reconnect"))
        assertFalse(linkLine(stays).contains("min"))
    }
}
