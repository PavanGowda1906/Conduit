package com.conduit.companion.ui

import com.conduit.companion.MediaKind
import com.conduit.companion.PhoneSetup
import com.conduit.companion.PhoneSurface
import com.conduit.companion.SurfacesWire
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
        access: List<AccessItem> = emptyList(),
        surfaces: SurfacesWire.State? = null,
    ) = CompanionStatus(
        link = link, lanListening = false, wirelessEnabled = false, pairState = pair, peerId = null,
        computerName = name, pairing = null, pairingError = null, localIps = emptyList(), callAwareness = false,
        hasTelephony = true, access = access, ringing = ringing, media = media, surfaces = surfaces,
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

    private val camera = AccessItem(AccessId.Camera, "Camera", "", "photo_camera", granted = true, required = false, actionLabel = null)
    private val all = PhoneSurface.entries.toSet()

    @Test
    fun tilesStartAndStopOnTheComputer() {
        val idle = status(LinkState.ConnectedEthernet, access = listOf(camera), surfaces = SurfacesWire.State(all, emptySet(), ""))
        val busy = idle.copy(surfaces = SurfacesWire.State(all, all, ""))
        for (s in PhoneSurface.entries) {
            val off = surfaceTile(idle, s, null)
            assertEquals(s.name, SurfaceTap.Ask(true), off.tap)
            assertTrue(off.enabled && !off.live)
            assertEquals("Starting…", surfaceTile(idle, s, true).subtitle)
            val on = surfaceTile(busy, s, null)
            assertEquals(s.name, SurfaceTap.Ask(false), on.tap)
            assertTrue(on.enabled && on.live)
            assertEquals("On · tap to stop", on.subtitle)
            assertEquals("Stopping…", surfaceTile(busy, s, false).subtitle)
            assertEquals("On · tap to stop", surfaceTile(busy, s, true).subtitle)
        }
    }

    @Test
    fun aQuickSecondTapIsNotSent() {
        var now = 5L
        val hold = RequestHold { now }
        assertTrue(hold.take())
        now += 1_000 // the computer still leaves this one out
        assertFalse(hold.take())
        now += RequestHold.HOLD_MS - 1_000
        assertTrue("and the refused tap did not make it longer", hold.take())
    }

    @Test
    fun aTileThatCannotStartSaysWhy() {
        val why = "PC Mode needs the cable or Wireless scrcpy."
        val some = SurfacesWire.State(setOf(PhoneSurface.Mirror, PhoneSurface.Camera), emptySet(), why)
        val on = status(LinkState.ConnectedWifi, surfaces = some)
        val pc = surfaceTile(on, PhoneSurface.PcMode, null)
        assertFalse(pc.enabled)
        assertEquals(SurfaceTap.Explain(why), pc.tap)
        assertEquals("the camera needs Android's yes first", SurfaceTap.AllowCamera, surfaceTile(on, PhoneSurface.Camera, null).tap)
        // Not connected (also for the moment the last state is still known), and a computer that says nothing.
        val gone = surfaceTile(status(LinkState.Waiting, surfaces = some.copy(running = all)), PhoneSurface.Mirror, null)
        assertEquals(SurfaceTap.Explain("Connect to your computer first."), gone.tap)
        assertFalse(gone.enabled || gone.live)
        val old = surfaceTile(status(LinkState.ConnectedWifi), PhoneSurface.Mirror, null)
        assertTrue((old.tap as SurfaceTap.Explain).message.contains("Update Conduit"))
        assertFalse(old.enabled)
    }

    @Test
    fun theEncryptedStreamShowsWithoutTheComputersWord() {
        val old = status(LinkState.ConnectedWifi, media = MediaKind.Camera)
        assertEquals(SurfaceTap.StopCameraHere, surfaceTile(old, PhoneSurface.Camera, null).tap)
        val mirror = surfaceTile(old.copy(media = MediaKind.Mirror), PhoneSurface.Mirror, null)
        assertTrue(mirror.live && mirror.enabled && mirror.tap is SurfaceTap.Explain)
    }

    @Test
    fun ethernetIsNotCalledWifi() {
        val cable = status(LinkState.ConnectedEthernet)
        assertTrue(cable.connected)
        for (line in listOf(linkLine(cable), heroLine(cable))) assertTrue(line, "Ethernet" in line && "Wi-Fi" !in line)
    }
}
