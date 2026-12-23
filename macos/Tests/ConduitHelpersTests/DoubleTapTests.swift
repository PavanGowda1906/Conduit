// Phase 2, written first: the code under test does not exist yet. Remove this `#if` to start (see
// section 1d of docs/design/2026-12-23-screen-power-and-hardening-plan.md).
#if CONDUIT_PHASE2
import ConduitHelpers
import Foundation
import Testing

@Suite struct DoubleTapTests {
    /// Runs a phone script in a local shell with `fakes` standing in for the phone's commands.
    private func sh(_ command: [String], _ fakes: String) throws -> [String] {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", fakes + "\n" + command.joined(separator: " ")]
        let out = Pipe()
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
    }

    private static let devices = """
    add device 1: /dev/input/event5
      name:     "vivo_fp"
        ABS (0003): ABS_MT_TRACKING_ID    : value 0
    add device 2: /dev/input/event4
      name:     "vivo_ts"
        ABS (0003): ABS_MT_TRACKING_ID    : value 0
    add device 3: /dev/input/event3
      name:     "vivo_ts_fp"
        ABS (0003): ABS_MT_TRACKING_ID    : value 0
    """

    /// One finger contact as `getevent -lt` prints it (positions are 10 per pixel, in hex).
    private func contact(at t: Double, for d: Double = 0.06, x: Int = 5000, y: Int = 9000, toX: Int? = nil) -> [String] {
        func l(_ t: Double, _ k: String, _ v: String) -> String { String(format: "[ %.6f] EV_ABS       %@  %@", t, k, v) }
        var out = [l(t, "ABS_MT_TRACKING_ID", "000057a1"),
                   l(t, "ABS_MT_POSITION_X", String(format: "%08x", x)), l(t, "ABS_MT_POSITION_Y", String(format: "%08x", y)),
                   l(t, "SYN_REPORT", "00000000")]
        if let toX { out += [l(t + d / 2, "ABS_MT_POSITION_X", String(format: "%08x", toX)), l(t + d / 2, "SYN_REPORT", "00000000")] }
        return out + [l(t + d, "ABS_MT_TRACKING_ID", "ffffffff"), l(t + d, "SYN_REPORT", "00000000")]
    }

    private func watch(_ lines: [String]) throws -> [String] {
        try sh(PhoneShellCommand.watchGlass, """
        getevent() {
          case "$*" in
          -pl) cat <<'X'
        \(Self.devices)
        X
          ;;
          "-lt /dev/input/event4") cat <<'X'
        \(lines.joined(separator: "\n"))
        X
          ;;
          esac
        }
        """)
    }

    @Test func twoQuickTapsInOnePlaceAreADoubleTap() throws {
        #expect(try watch(contact(at: 100) + contact(at: 100.2)) == ["TAP2"])
        // A third tap does not make a second pair; two pairs are two.
        #expect(try watch(contact(at: 100) + contact(at: 100.2) + contact(at: 100.4)) == ["TAP2"])
        #expect(try watch(contact(at: 100) + contact(at: 100.2) + contact(at: 102) + contact(at: 102.2)) == ["TAP2", "TAP2"])
    }

    @Test func otherTouchesAreNot() throws {
        #expect(try watch(contact(at: 100)).isEmpty)
        #expect(try watch(contact(at: 100) + contact(at: 100.6)).isEmpty, "too slow")
        #expect(try watch(contact(at: 100) + contact(at: 100.2, x: 9500)).isEmpty, "two places")
        #expect(try watch(contact(at: 100, for: 0.5) + contact(at: 100.6)).isEmpty, "a long press")
        #expect(try watch(contact(at: 100, x: 9000, toX: 2000) + contact(at: 100.2, x: 9000, toX: 2000)).isEmpty, "page swipes")
        #expect(try watch(contact(at: 100) + contact(at: 100.2, x: 5000, toX: 9000)).isEmpty, "tap, then swipe")
    }

    // Axis values are only sent when they change, so a second tap may carry no position at all.
    @Test func anUnchangedPositionStillCounts() throws {
        let second = contact(at: 100.2).filter { !$0.contains("POSITION") }
        #expect(try watch(contact(at: 100) + second) == ["TAP2"])
    }

    @Test func aSecondFingerIsNotADoubleTap() throws {
        let pinch = ["[ 100.200000] EV_ABS       ABS_MT_SLOT          00000001"]
        #expect(try watch(contact(at: 100) + pinch + contact(at: 100.2)).isEmpty)
    }

    @Test func theDarkGlassReportsAWakeAndNothingLeaksOut() throws {
        let wake = ["[ 100.0] EV_KEY       KEY_WAKEUP           DOWN", "[ 100.1] EV_KEY       KEY_WAKEUP           UP",
                    "[ 100.2] EV_KEY       KEY_NAV_CHART        DOWN"]
        #expect(try watch(wake) == ["WAKE"])
    }

    @Test func homeCountsOnlyWhenItIsStillInFront() throws {
        func front(_ window: String) throws -> Bool {
            let out = try sh(PhoneShellCommand.homeInFront, "sleep() { :; }; dumpsys() { echo '  mCurrentFocus=Window{a1 u0 \(window)}'; }")
            return GlassEvent.homeAnswer(out.joined(separator: "\n"))
        }
        #expect(try front("com.android.launcher3/com.bbk.launcher2.Launcher"))
        #expect(try !front("com.whatsapp/com.whatsapp.HomeActivity"))
        #expect(try !front("NotificationShade"))
        #expect(try !front("com.android.launcher3/com.bbk.launcher2.settings.LauncherSettings"))
    }

    // Only a gesture the user has switched on is taken over, and it goes back to the same phone.
    @Test func theSettingIsReadBeforeItIsTaken() throws {
        #expect(DoubleTapLock.isOn("1\n") && !DoubleTapLock.isOn("0") && !DoubleTapLock.isOn("null"))
        let fake = "getprop() { echo ABC123; }; settings() { echo \"$*\"; }"
        #expect(try sh(PhoneShellCommand.setDoubleTapLock(on: false, serialNo: "ABC123"), fake)
            == ["put system vivo_dblclick_to_off_screen 0"])
        #expect(try sh(PhoneShellCommand.setDoubleTapLock(on: true, serialNo: "OTHER1"), fake) == ["Error: another phone"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setDoubleTapLock(on: true, serialNo: "a; reboot") }
    }

    @Test func whatEachGestureDoes() {
        #expect(GlassEvent.parse(line: "TAP2") == .doubleTap)
        #expect(GlassEvent.parse(line: "WAKE") == .wake)
        #expect(GlassEvent.parse(line: "Error: no touch screen") == nil)
        // On the glass: a lit panel goes off if home is in front, a dark one comes on at once.
        #expect(GlassEvent.doubleTap.response(panelOff: false) == .ifHome(turnOff: true))
        #expect(GlassEvent.doubleTap.response(panelOff: true) == nil)
        #expect(GlassEvent.wake.response(panelOff: true) == .now(turnOff: false))
        #expect(GlassEvent.wake.response(panelOff: false) == nil)
        // In the mirror: both ways, only on the home screen (a double-click in an app is the app's).
        #expect(GlassEvent.mirrorDoubleClick.response(panelOff: false) == .ifHome(turnOff: true))
        #expect(GlassEvent.mirrorDoubleClick.response(panelOff: true) == .ifHome(turnOff: false))
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: double click") == .doubleClick)
        #expect(ScrcpyNotice.parse(line: "[server] INFO: Device display turned off") == .panel(on: false))
        #expect(ScrcpyNotice.parse(line: "INFO: Texture: 716x1600") == nil)
    }
}
#endif
