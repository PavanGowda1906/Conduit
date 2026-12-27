import ConduitHelpers
import CoreGraphics
import Foundation
import Testing

@Suite struct PcModePhaseTests {
    private let display = VirtualDisplayInfo(width: 2928, height: 1744, dpi: 320, displayId: 42)

    @Test func normalLifecycle() {
        var p = PcModePhase.idle
        p = p.handling(.start)
        #expect(p == .preparing)
        p = p.handling(.prepared)
        #expect(p == .launching)
        p = p.handling(.displayReady(display))
        #expect(p == .running(display))
        #expect(p.display == display)
        p = p.handling(.stop)
        #expect(p == .stopping)
        p = p.handling(.ended)
        #expect(p == .idle)
        #expect(!p.isActive)
    }

    @Test func stopDuringPreparationWinsOverLateEvents() {
        var p = PcModePhase.preparing.handling(.stop)
        #expect(p == .stopping)
        p = p.handling(.prepared)
        #expect(p == .stopping)
        p = p.handling(.displayReady(display))
        #expect(p == .stopping)
        #expect(p.handling(.ended) == .idle)
    }

    @Test func ignoresEventsThatDoNotApply() {
        #expect(PcModePhase.idle.handling(.stop) == .idle)
        #expect(PcModePhase.idle.handling(.displayReady(display)) == .idle)
        #expect(PcModePhase.running(display).handling(.start) == .running(display))
        #expect(PcModePhase.running(display).handling(.failed) == .running(display))
        #expect(PcModePhase.launching.handling(.failed) == .idle)
        // The window was closed or the phone unplugged.
        #expect(PcModePhase.running(display).handling(.ended) == .idle)
    }
}

@Suite struct FreeformSettingsPlanTests {
    @Test func parsesSettingsValuesStrictly() {
        #expect(SettingValue.parse("null\n") == .unset)
        #expect(SettingValue.parse("0") == .int(0))
        #expect(SettingValue.parse(" 1\r\n") == .int(1))
        for bad in ["", "-1", "1 0", "true", "Exception", "١", "1234567890"] {
            #expect(SettingValue.parse(bad) == nil, "\(bad)")
        }
        #expect(FreeformSettingsPlan.needsChange(.unset, target: 1))
        #expect(FreeformSettingsPlan.needsChange(.int(1), target: 0))
        #expect(!FreeformSettingsPlan.needsChange(.int(0), target: 0))
    }

    /// PC Mode needs freeform windows on and forced desktop decorations off (vivo's launcher
    /// crash-loops on a decorated display above 1080p).
    /// scrcpy starts again with another encoder: a new display, the same session.
    @Test func aRestartWaitsForTheNewDisplay() {
        let first = VirtualDisplayInfo(width: 1920, height: 1080, dpi: 240, displayId: 1)
        let second = VirtualDisplayInfo(width: 1920, height: 1080, dpi: 240, displayId: 2)
        let running = PcModePhase.launching.handling(.displayReady(first))
        #expect(running.handling(.restarting) == .launching)
        #expect(running.handling(.restarting).handling(.displayReady(second)) == .running(second))
        #expect(PcModePhase.launching.handling(.restarting) == .launching)
        #expect(PcModePhase.stopping.handling(.restarting) == .stopping)
        #expect(PcModePhase.idle.handling(.restarting) == .idle)
    }

    /// What people would otherwise have to find in Developer options.
    @Test func targetsFreeformOnAndForcedDesktopOff() {
        let targets = Dictionary(uniqueKeysWithValues: FreeformSettingsPlan.targets.map { ($0.setting, $0.value) })
        #expect(targets == [.enableFreeformSupport: 1, .forceDesktopModeOnExternalDisplays: 0, .forceResizableActivities: 1])
    }

    @Test func journalsRoundTripAndKeepTheOldestRecord() throws {
        let first = FreeformSettingsJournal(phoneSerialNo: "TESTSERIAL00001", originals: [.forceDesktopModeOnExternalDisplays: .int(1)])
        let later = FreeformSettingsJournal(phoneSerialNo: "TESTSERIAL00001",
                                            originals: [.forceDesktopModeOnExternalDisplays: .int(0), .enableFreeformSupport: .unset])
        let other = FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .int(0)])
        let list = FreeformSettingsPlan.adding(other, to: FreeformSettingsPlan.adding(later, to: [first]))
        #expect(list.count == 2)
        #expect(list[0].originals == [.forceDesktopModeOnExternalDisplays: .int(1), .enableFreeformSupport: .unset])
        #expect(list[1] == other)
        let data = try #require(FreeformSettingsPlan.encodeJournals(list))
        #expect(FreeformSettingsPlan.decodeJournals(data) == list)
        #expect(FreeformSettingsPlan.decodeJournals(Data("garbage".utf8)).isEmpty)
        #expect(FreeformSettingsPlan.decodeJournals(nil).isEmpty)
        let bad = try #require(FreeformSettingsPlan.encodeJournals([FreeformSettingsJournal(phoneSerialNo: "a b;c", originals: [.enableFreeformSupport: .unset])]))
        #expect(FreeformSettingsPlan.decodeJournals(bad).isEmpty)
    }

    @Test func journalsDropUnknownSettingsAndReadTheFirstFormat() throws {
        let tampered = Data(#"[{"phoneSerialNo":"R58N123ABC","originals":{"adb_enabled":{"int":{"_0":0}},"enable_freeform_support":{"unset":{}}}}]"#.utf8)
        // Only settings Conduit manages survive, so a journal can never name another setting.
        #expect(FreeformSettingsPlan.decodeJournals(tampered) == [FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .unset])])
        let legacy = Data(#"[{"phoneSerialNo":"R58N123ABC","enableFreeformSupport":{"int":{"_0":0}}}]"#.utf8)
        #expect(FreeformSettingsPlan.decodeJournals(legacy) == [FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .int(0)])])
    }

    @Test func screenOffFlagRoundTripsAndOldJournalsDecodeWithoutIt() throws {
        let journal = FreeformSettingsJournal(phoneSerialNo: "TESTSERIAL00001",
                                              originals: [.enableFreeformSupport: .int(0)], displayPoweredOff: true)
        let data = try #require(FreeformSettingsPlan.encodeJournals([journal]))
        #expect(FreeformSettingsPlan.decodeJournals(data) == [journal])
        #expect(FreeformSettingsPlan.decodeJournals(data).first?.displayPoweredOff == true)
        // Written before Screen Off existed: no key, so the display was never powered off.
        let old = Data(#"[{"phoneSerialNo":"R58N123ABC","originals":{"enable_freeform_support":{"unset":{}}}}]"#.utf8)
        let decoded = FreeformSettingsPlan.decodeJournals(old)
        #expect(decoded == [FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .unset])])
        #expect(decoded.first?.displayPoweredOff == false)
        // A malformed flag is treated as absent.
        let odd = Data(#"[{"phoneSerialNo":"R58N123ABC","originals":{"enable_freeform_support":{"unset":{}}},"displayPoweredOff":"yes"}]"#.utf8)
        #expect(FreeformSettingsPlan.decodeJournals(odd).first?.displayPoweredOff == false)
    }

    @Test func aFlagOnlyJournalSurvivesDecoding() throws {
        let flagOnly = FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [:], displayPoweredOff: true)
        let empty = FreeformSettingsJournal(phoneSerialNo: "TESTSERIAL00001", originals: [:])
        #expect(!flagOnly.isEmpty)
        #expect(empty.isEmpty)
        let data = try #require(FreeformSettingsPlan.encodeJournals([flagOnly, empty]))
        #expect(FreeformSettingsPlan.decodeJournals(data) == [flagOnly])
        let raw = Data(#"[{"phoneSerialNo":"R58N123ABC","originals":{},"displayPoweredOff":true}]"#.utf8)
        #expect(FreeformSettingsPlan.decodeJournals(raw) == [flagOnly])
    }

    @Test func markingAndClearingTheScreenOffFlag() {
        let serial = "TESTSERIAL00001"
        let other = FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .int(0)])
        // No journal for the phone yet: one is created with no originals.
        var list = FreeformSettingsPlan.markingDisplayPoweredOff(phoneSerialNo: serial, in: [other])
        #expect(list == [other, FreeformSettingsJournal(phoneSerialNo: serial, originals: [:], displayPoweredOff: true)])
        // Marking twice changes nothing.
        #expect(FreeformSettingsPlan.markingDisplayPoweredOff(phoneSerialNo: serial, in: list) == list)
        // Settings journaled later join the same record and keep the flag.
        list = FreeformSettingsPlan.adding(FreeformSettingsJournal(phoneSerialNo: serial, originals: [.forceDesktopModeOnExternalDisplays: .int(1)]), to: list)
        #expect(list[1] == FreeformSettingsJournal(phoneSerialNo: serial, originals: [.forceDesktopModeOnExternalDisplays: .int(1)],
                                                   displayPoweredOff: true))
        // Clearing the flag keeps the originals.
        let cleared = FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serial, in: list)
        #expect(cleared == [other, FreeformSettingsJournal(phoneSerialNo: serial, originals: [.forceDesktopModeOnExternalDisplays: .int(1)])])
        // Putting the settings back keeps a pending flag.
        let restored = FreeformSettingsPlan.removingOriginals(phoneSerialNo: serial, in: list)
        #expect(restored == [other, FreeformSettingsJournal(phoneSerialNo: serial, originals: [:], displayPoweredOff: true)])
        // Other phones are never touched.
        #expect(FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: "NOPE", in: list) == list)
    }

    @Test func clearingTheLastThingRemovesTheJournal() {
        let serial = "TESTSERIAL00001"
        let other = FreeformSettingsJournal(phoneSerialNo: "R58N123ABC", originals: [.enableFreeformSupport: .int(0)])
        let flagOnly = FreeformSettingsPlan.markingDisplayPoweredOff(phoneSerialNo: serial, in: [other])
        #expect(FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serial, in: flagOnly) == [other])
        let settingsOnly = [FreeformSettingsJournal(phoneSerialNo: serial, originals: [.enableFreeformSupport: .unset]), other]
        #expect(FreeformSettingsPlan.removingOriginals(phoneSerialNo: serial, in: settingsOnly) == [other])
        let both = FreeformSettingsPlan.markingDisplayPoweredOff(phoneSerialNo: serial, in: settingsOnly)
        let afterBoth = FreeformSettingsPlan.clearingDisplayPoweredOff(
            phoneSerialNo: serial, in: FreeformSettingsPlan.removingOriginals(phoneSerialNo: serial, in: both))
        #expect(afterBoth == [other])
        #expect(FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: "R58N123ABC", in: [other]) == [other])
    }

    @Test func adaptiveBrightnessIsJournaledUntilItIsOnAgain() throws {
        let serial = "TESTSERIAL00001"
        let settings = FreeformSettingsJournal(phoneSerialNo: serial, originals: [.enableFreeformSupport: .int(0)])
        let noted = FreeformSettingsPlan.markingAdaptiveBrightnessOff(phoneSerialNo: serial, in: [settings])
        #expect(noted == [FreeformSettingsJournal(phoneSerialNo: serial, originals: [.enableFreeformSupport: .int(0)], adaptiveBrightnessOff: true)])
        // It survives a crash, and the end of everything else.
        let read = FreeformSettingsPlan.decodeJournals(FreeformSettingsPlan.encodeJournals(noted))
        #expect(read == noted)
        let alone = FreeformSettingsPlan.removingOriginals(phoneSerialNo: serial, in: read)
        #expect(alone == [FreeformSettingsJournal(phoneSerialNo: serial, originals: [:], adaptiveBrightnessOff: true)])
        #expect(FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serial, in: alone) == alone)
        #expect(FreeformSettingsPlan.clearingAdaptiveBrightnessOff(phoneSerialNo: serial, in: alone).isEmpty)
        // A journal of an older version has no such flag.
        let old = Data(#"[{"phoneSerialNo":"R58N123ABC","originals":{},"displayPoweredOff":true}]"#.utf8)
        #expect(FreeformSettingsPlan.decodeJournals(old).first?.adaptiveBrightnessOff == false)
    }
}

@Suite struct PcModeSettingsTests {
    @Test func roundTripsAndDefaultsMissingFields() throws {
        let s = PcModeSettings(resolution: .fixed(width: 2560, height: 1440, dpi: 200), density: .compact,
                               style: .windowed, screenID: 3, audioEnabled: false, moveAppsToPhoneOnClose: true)
        let data = try JSONEncoder().encode(s)
        #expect(try JSONDecoder().decode(PcModeSettings.self, from: data) == s)
        #expect(try JSONDecoder().decode(PcModeSettings.self, from: Data("{}".utf8)) == PcModeSettings())
        let bad = Data(#"{"fixedWidth":10,"fixedHeight":1080,"fixedDpi":160,"density":"huge","style":"windowed"}"#.utf8)
        let decoded = try JSONDecoder().decode(PcModeSettings.self, from: bad)
        #expect(decoded.resolution == .matchScreen)
        #expect(decoded.density == .standard)
        #expect(decoded.style == .windowed)
        #expect(!PcModeSettings().moveAppsToPhoneOnClose)
    }
}

@Suite struct DesktopDisplayPlannerTests {
    /// 13" MacBook Air: 1470x956 pt at 2x, 33 pt menu bar, Dock hidden.
    private let air = DesktopScreenGeometry(frame: CGRect(x: 0, y: 0, width: 1470, height: 956),
                                            visibleFrame: CGRect(x: 0, y: 0, width: 1470, height: 923), backingScale: 2)

    /// R-35: the session survives only while the screen it started on is attached unchanged.
    @Test func screenChangesEndTheSessionUnlessItsScreenIsUnchanged() {
        let laptop = DesktopScreenIdentity(id: 1, frame: CGRect(x: 0, y: 0, width: 1470, height: 956), backingScale: 2)
        let external = DesktopScreenIdentity(id: 2, frame: CGRect(x: 1470, y: 0, width: 2560, height: 1440), backingScale: 1)
        #expect(DesktopDisplayPlanner.stillMatches(sessionScreen: external, currentScreens: [laptop, external]))
        #expect(!DesktopDisplayPlanner.stillMatches(sessionScreen: external, currentScreens: [laptop]), "unplugged")
        var moved = external
        moved.frame.origin.x = -2560
        #expect(!DesktopDisplayPlanner.stillMatches(sessionScreen: external, currentScreens: [laptop, moved]), "rearranged")
        var rescaled = external
        rescaled.frame.size = CGSize(width: 1920, height: 1080)
        #expect(!DesktopDisplayPlanner.stillMatches(sessionScreen: external, currentScreens: [laptop, rescaled]), "resolution")
        #expect(!DesktopDisplayPlanner.stillMatches(sessionScreen: nil, currentScreens: [laptop]))
    }

    /// R-35: a Dock that appears changes the visible frame only, so the session's screen still matches
    /// even though a fresh plan for that screen would differ.
    @Test func dockChangeAloneKeepsTheSession() throws {
        let p = try #require(DesktopDisplayPlanner.plan(screen: air, primaryScreenHeight: 956))
        let withDock = DesktopScreenGeometry(frame: air.frame,
                                             visibleFrame: CGRect(x: 0, y: 70, width: 1470, height: 853), backingScale: 2)
        let replanned = try #require(DesktopDisplayPlanner.plan(screen: withDock, primaryScreenHeight: 956))
        #expect(replanned.height != p.height, "the old whole-plan comparison would have stopped the session")
        let screen = DesktopScreenIdentity(id: 1, frame: air.frame, backingScale: air.backingScale)
        let sameScreenWithDock = DesktopScreenIdentity(id: 1, frame: withDock.frame, backingScale: withDock.backingScale)
        #expect(DesktopDisplayPlanner.stillMatches(sessionScreen: screen, currentScreens: [sameScreenWithDock]))
    }

    @Test func retinaLaptopIsPixelExactAt240Dpi() throws {
        let p = try #require(DesktopDisplayPlanner.plan(screen: air, primaryScreenHeight: 956))
        #expect(p.width == 2928 && p.height == 1744)
        #expect(p.width % 16 == 0 && p.height % 16 == 0)
        #expect(p.dpi == 240)
        #expect(p.isPixelExact)
        #expect(p.borderless)
        #expect(p.windowWidth == 1464 && p.windowHeight == 872)
        #expect(p.windowX == 3)
        // Bottom edge at y=48 (AppKit) leaves the taskbar strip free: SDL y = 956 - (48 + 872).
        #expect(p.windowY == 36)
        #expect(p.taskbarFrame == CGRect(x: 0, y: 0, width: 1470, height: 48))
    }

    @Test func densityChangesOnlyTheDpi() throws {
        let compact = try #require(DesktopDisplayPlanner.plan(density: .compact, screen: air, primaryScreenHeight: 956))
        let large = try #require(DesktopDisplayPlanner.plan(density: .large, screen: air, primaryScreenHeight: 956))
        #expect(compact.dpi == 208 && large.dpi == 288)
        #expect(compact.width == 2928 && large.width == 2928)
    }

    /// 1440x900 external monitor at 1x, to the right of the laptop.
    @Test func oneXExternalMonitor() throws {
        let ext = DesktopScreenGeometry(frame: CGRect(x: 1470, y: 0, width: 1440, height: 900),
                                        visibleFrame: CGRect(x: 1470, y: 0, width: 1440, height: 875), backingScale: 1)
        let p = try #require(DesktopDisplayPlanner.plan(screen: ext, primaryScreenHeight: 956))
        #expect(p.width == 1440 && p.height == 816)
        #expect(p.dpi == 120)
        #expect(p.isPixelExact)
        #expect(p.windowX == 1470 && p.windowWidth == 1440 && p.windowHeight == 816)
        #expect(p.windowY == 956 - (48 + 816))
        #expect(p.taskbarFrame == CGRect(x: 1470, y: 0, width: 1440, height: 48))
    }

    /// A 1080p monitor left of and below the primary screen (negative origin).
    @Test func screenWithNegativeOrigin() throws {
        let left = DesktopScreenGeometry(frame: CGRect(x: -1920, y: -200, width: 1920, height: 1080),
                                         visibleFrame: CGRect(x: -1920, y: -200, width: 1920, height: 1055), backingScale: 1)
        let p = try #require(DesktopDisplayPlanner.plan(screen: left, primaryScreenHeight: 956))
        #expect(p.width == 1920 && p.height == 992)
        #expect(p.windowX == -1920)
        #expect(p.windowY == 956 - (-152 + 992))
        #expect(p.taskbarFrame.minY == -200)
    }

    /// 6K display at 2x: capped to the encoder limit and scaled to fill.
    @Test func largeScreensAreCappedAtTheEncoderLimit() throws {
        let xdr = DesktopScreenGeometry(frame: CGRect(x: 0, y: 0, width: 3008, height: 1692),
                                        visibleFrame: CGRect(x: 0, y: 0, width: 3008, height: 1667), backingScale: 2)
        let p = try #require(DesktopDisplayPlanner.plan(screen: xdr, primaryScreenHeight: 1692))
        #expect(p.width <= 3840 && p.height <= 2160)
        #expect(p.width % 16 == 0 && p.height % 16 == 0)
        #expect(!p.isPixelExact)
        #expect(p.windowWidth == 3008)
        #expect(p.windowHeight <= 1667 - 48)
        #expect(p.dpi == Int((160 * 0.75 * Double(p.width) / 3008).rounded()))
    }

    @Test func windowedStyleLeavesRoomForTheTitleBar() throws {
        let p = try #require(DesktopDisplayPlanner.plan(style: .windowed, screen: air, primaryScreenHeight: 956))
        #expect(!p.borderless)
        #expect(p.height == 1680)
        #expect(p.windowY == 956 - (48 + 840))
        // Content top plus the title bar stays under the menu bar.
        #expect(CGFloat(48 + 840) + DesktopDisplayPlanner.titleBarHeight <= 923)
        #expect(p.taskbarFrame.width == CGFloat(p.windowWidth))
        #expect(p.taskbarFrame.minX == CGFloat(p.windowX))
    }

    @Test func fixedPresetsKeepTheirSizeAndDpi() throws {
        let fill = try #require(DesktopDisplayPlanner.plan(resolution: .fixed(width: 1920, height: 1080, dpi: 160),
                                                           screen: air, primaryScreenHeight: 956))
        #expect(fill.width == 1920 && fill.height == 1080 && fill.dpi == 160)
        #expect(fill.windowWidth == 1470)
        #expect(!fill.isPixelExact)
        let windowed = try #require(DesktopDisplayPlanner.plan(resolution: .fixed(width: 1920, height: 1080, dpi: 160),
                                                               style: .windowed, screen: air, primaryScreenHeight: 956))
        #expect(windowed.windowWidth == 960 && windowed.windowHeight == 540)
        #expect(windowed.isPixelExact)
    }

    @Test func rejectsTinyScreensAndInvalidPresets() {
        let tiny = DesktopScreenGeometry(frame: CGRect(x: 0, y: 0, width: 200, height: 150),
                                         visibleFrame: CGRect(x: 0, y: 0, width: 200, height: 150), backingScale: 1)
        #expect(DesktopDisplayPlanner.plan(screen: tiny, primaryScreenHeight: 150) == nil)
        #expect(DesktopDisplayPlanner.plan(resolution: .fixed(width: 10, height: 1080, dpi: 160), screen: air, primaryScreenHeight: 956) == nil)
    }
}

/// What the PC Mode card says about phone settings that still have to be put back. The journal of one
/// phone never bothers the user while another one is in use.
@Suite struct RestoreNoticeTests {
    @Test func aCleanPhoneClearsTheNoticeEvenWhenAnotherOneStillWaits() {
        var n = RestoreNotice()
        n.sessionEnded(.unreachable)
        #expect(n.pending == .unreachable)
        n.checked(.clean, on: "bridge-1")
        #expect(n.pending == nil)
        // Its journal is another phone's: asking this one again changes nothing.
        #expect(!n.shouldCheck("bridge-1"))
        #expect(n.shouldCheck("bridge-2"))
    }

    /// Found on 27 Dec 2026: one failed question at the start showed a warning for a phone that owed nothing.
    @Test func aPhoneThatDidNotAnswerIsNoWarningByItself() {
        var n = RestoreNotice()
        n.checked(.unreachable, on: "bridge-1")
        #expect(n.pending == nil)
        #expect(n.shouldCheck("bridge-1"))
    }

    @Test func whatIsLeftIsShownUntilItIsDone() {
        var n = RestoreNotice()
        n.checked(.partial(displayStillOff: false, settingsLeft: 2), on: "usb")
        #expect(n.pending == .partial(displayStillOff: false, settingsLeft: 2))
        // Unplugged during the next try: still owed.
        n.checked(.unreachable, on: "usb")
        #expect(n.pending == .partial(displayStillOff: false, settingsLeft: 2))
        #expect(n.shouldCheck("usb"))
        n.checked(.clean, on: "usb")
        #expect(n.pending == nil)
    }

    @Test func aNewSessionIsCheckedAgain() {
        var n = RestoreNotice()
        n.checked(.clean, on: "usb")
        n.sessionEnded(.partial(displayStillOff: true, settingsLeft: 0))
        #expect(n.shouldCheck("usb"))
        n.sessionEnded(.clean)
        #expect(n.pending == nil)
    }
}
