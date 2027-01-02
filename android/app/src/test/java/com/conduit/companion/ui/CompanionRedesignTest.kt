package com.conduit.companion.ui

import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.conduit.companion.CameraLens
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
        val there = status(LinkState.ConnectedUsb, surfaces = SurfacesWire.State(all, setOf(PhoneSurface.Camera), ""))
        assertEquals("shown by the computer's own way", LiveActivity.Camera, liveActivity(there))
        assertNull(liveActivity(there.copy(link = LinkState.Waiting)))
    }

    @Test
    fun restrictedSummaryReportsWhatAndroidSaid() {
        assertTrue(restrictedSummary(status().copy(restricted = PhoneSetup.RestrictedState.Blocked)).contains("Android says it blocks"))
        val unknown = restrictedSummary(status())
        assertTrue("claims no block that Android doesn't report: $unknown", unknown.startsWith("If "))
    }

    @Test
    fun setupDescribesPermissionsNotWhatRunsNow() {
        for (id in AccessId.entries) {
            val on = CompanionStatus.accessLine(id, granted = true)
            val off = CompanionStatus.accessLine(id, granted = false)
            assertTrue(on, on.startsWith("Allowed. "))
            assertFalse(off, off.contains("Allowed") || off.startsWith("Optional"))
        }
        for (id in listOf(AccessId.Notifications, AccessId.Files)) {
            assertTrue("needs the computer too", CompanionStatus.accessLine(id, granted = true).contains("while it is connected"))
        }
    }

    @Test
    fun onlyRequiredPermissionsAreCounted() {
        fun item(id: AccessId, required: Boolean, granted: Boolean) = AccessItem(id, id.name, "", "info", granted, required, null)
        val s = status(access = listOf(
            item(AccessId.Notifications, required = true, granted = true), item(AccessId.Files, required = true, granted = false),
            item(AccessId.Camera, required = false, granted = true), item(AccessId.Input, required = false, granted = false),
        ))
        assertEquals(2, s.required.size)
        assertEquals("the steps left and the count next to them agree", 1, s.required.size - s.attentionCount)
        assertEquals(1, s.attentionCount)
    }

    @Test
    fun everyAccessItemHasSteps() {
        AccessId.entries.forEach { assertTrue(it.name, accessSteps(it).isNotEmpty()) }
        assertTrue(adbScript().contains(PhoneSetup.NOTIFICATION_LISTENER))
        assertEquals("remote_pc", CompanionRoutes.REMOTE_PC)
        assertEquals("Control the computer", routeTitle(CompanionRoutes.REMOTE_PC))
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
    fun theOtherCameraIsOneTapAwayWhileTheComputerCanSwitch() {
        val on = SurfacesWire.State(all, setOf(PhoneSurface.Camera), "", CameraLens.Back)
        fun other(s: SurfacesWire.State?, link: LinkState = LinkState.ConnectedWifi) = otherLens(status(link, surfaces = s))
        assertEquals(CameraLens.Front, other(on))
        assertEquals(CameraLens.Back, other(on.copy(lens = CameraLens.Front)))
        assertNull("recording, one lens only, or an older computer", other(on.copy(lens = null)))
        assertNull(other(null))
        assertNull(other(on, LinkState.Waiting))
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
    fun withoutAComputerPairingComesFirst() {
        for (link in LinkState.entries) assertEquals(link.name, HeroStage.Unpaired, heroStage(status(link, pair = PairState.Unpaired)))
        assertEquals(HeroStage.Off, heroStage(status(LinkState.ServiceStopped)))
        assertEquals(HeroStage.Paused, heroStage(status(LinkState.Paused)))
        assertEquals(HeroStage.Waiting, heroStage(status()))
        for (paired in listOf(false, true)) {
            val steps = cablePairingSteps(paired).joinToString()
            assertTrue("without the scanner it needs the cable", "USB debugging" in steps && "Plug this phone into the computer" in steps)
        }
    }

    @Test
    fun theMainButtonStandsOutInEveryLightTheme() {
        for (hue in 0..350 step 10) for (saturation in listOf(0.0, 0.1, 0.33, 0.55)) {
            val light = PixelPalette.derive(hue / 360.0, saturation, isDark = false)
            assertTrue("$hue $saturation", PixelPalette.contrast(light.strong, light.onStrong) >= 4.5)
            assertTrue("$hue $saturation", PixelPalette.contrast(light.strong, light.surfaceContainerHigh) >= 3)
            val dark = PixelPalette.derive(hue / 360.0, saturation, isDark = true)
            assertTrue("$hue $saturation", PixelPalette.contrast(dark.strong, dark.onStrong) >= 4.5)
        }
    }

    @Test
    fun tilesGoBelowEachOtherWhereTheirWordsWouldBeCut() {
        for ((width, text) in listOf(360 to 1f, 411 to 1f, 411 to 1.15f, 800 to 1.3f)) assertFalse("$width $text", oneColumn(width, text))
        for ((width, text) in listOf(320 to 1f, 360 to 1.3f, 411 to 1.3f, 411 to 2f, 800 to 2f)) assertTrue("$width $text", oneColumn(width, text))
        assertFalse("four words side by side at text size 1.3", veryTight(360, 1.3f))
        assertTrue(veryTight(360, 2f) && veryTight(320, 1.3f))
    }

    @Test
    fun theRoundButtonSaysWhatItDoes() {
        assertEquals("Connected · Cable. Opens Connect", statusPillLabel(status(LinkState.ConnectedUsb)))
        assertEquals("Conduit is off. Turns it on", statusPillLabel(status(LinkState.ServiceStopped)))
        assertEquals("No computer paired. Opens the scanner", statusPillLabel(status(LinkState.ServiceStopped, pair = PairState.Unpaired)))
        assertEquals("Paused. Reconnects", statusPillLabel(status(LinkState.Paused)))
    }

    @Test
    fun theHighlightFollowsTheChosenSegmentInBothDirections() {
        // Four segments of 90 with gaps of 4 in 372: the first one is on the right in Arabic.
        assertEquals(0f, segmentLeft(0f, 90f, 4f, 372f, LayoutDirection.Ltr), 0f)
        assertEquals(282f, segmentLeft(0f, 90f, 4f, 372f, LayoutDirection.Rtl), 0f)
        assertEquals(0f, segmentLeft(3f, 90f, 4f, 372f, LayoutDirection.Rtl), 0f)
    }

    @Test
    fun aSecurityCodeFitsAnyPhoneAndHasAWayOut() {
        // 320 dp less the edges of page, card and box, and the gaps, for six digits.
        val box = (320.dp - 40.dp - 40.dp - 32.dp - 44.dp) / 6
        assertTrue("$box", SasDigit * 0.68f < box)
        assertTrue("normal text is not made smaller", SasDigit >= 26.dp)
        val ask = unpairRequest("Studio-Laptop") {}
        assertEquals("Unpair Studio-Laptop?", ask.title)
        assertEquals("Unpair", ask.action.label)
        assertEquals("Unpair this computer?", unpairRequest(null) {}.title)
    }

    @Test
    fun ethernetIsNotCalledWifi() {
        val cable = status(LinkState.ConnectedEthernet)
        assertTrue(cable.connected)
        for (line in listOf(linkLine(cable), heroLine(cable))) assertTrue(line, "Ethernet" in line && "Wi-Fi" !in line)
    }
}
