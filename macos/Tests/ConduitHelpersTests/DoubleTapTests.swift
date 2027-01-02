import ConduitHelpers
import Foundation
import Testing

/// The phone-side scripts, run in a local shell against a fake phone whose state lives in files.
@Suite struct DoubleTapScriptTests {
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

    private static let launcher = "com.android.launcher3/com.bbk.launcher2.Launcher"

    /// `dumpsys window displays` as the V2437 prints it. The shade takes the focus, not the app's place.
    private static func windows(_ app: String, shade: Bool = false) -> String {
        let window = shade ? "com.android.systemui:adbf67e u0 NotificationShade type=2040 " : "9a3c1f0 u0 \(app) type=1 "
        return "echo '  mCurrentFocus=Window{\(window)}'; echo '  mFocusedApp=ActivityRecord{77f1c2e u0 \(app) t6 d0}'"
    }

    /// `dumpsys` on a phone with these windows.
    private static func dumpsys(_ windows: String, awake: Bool = true) -> String {
        """
        case "$*" in power) echo "  mWakefulness=\(awake ? "Awake" : "Asleep")";; "window displays") \(windows);; esac
        """
    }
    private static let home = dumpsys(windows(launcher))

    private final class Phone {
        let dir: URL
        private let process = Process()
        private let input = Pipe()
        private let output = Pipe()

        /// `getevent`: the shell lines that stand in for `getevent -lt /dev/input/event4`.
        /// `put`: what a `settings put` does. The file `slept` exists once the script has waited.
        init(setting: String = "1", serialNo: String = "ABC123", devices: String = DoubleTapScriptTests.devices,
             getevent: String = ":", dumpsys: String = DoubleTapScriptTests.home, put: String = "echo \"$4\" > setting") throws {
            dir = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-tap-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try (setting + "\n").write(to: dir.appendingPathComponent("setting"), atomically: true, encoding: .utf8)
            try devices.write(to: dir.appendingPathComponent("devices"), atomically: true, encoding: .utf8)
            fake = """
            cd '\(dir.path)'
            settings() { [ "$3" = vivo_dblclick_to_off_screen ] || return; if [ "$1" = put ]; then \(put); else cat setting; fi; }
            getprop() { case "$1" in ro.serialno) echo \(serialNo);; ro.build.version.sdk) echo 36;; *) cat "$1" 2>/dev/null;; esac; }
            cmd() { echo 'Activity #0:'; echo '  com.android.launcher3/com.bbk.launcher2.Launcher'; echo '  com.android.settings/.FallbackHome'; }
            setprop() { echo "$2" > "$1"; }
            sleep() { : > slept; }
            dumpsys() { \(dumpsys)
            }
            getevent() { case "$*" in -pl) cat devices;; "-lt /dev/input/event4") \(getevent)
            ;; esac; }

            """
        }
        private let fake: String

        var setting: String { (try? String(contentsOf: dir.appendingPathComponent("setting"), encoding: .utf8))?.trimmingCharacters(in: .newlines) ?? "?" }
        func set(_ value: String) throws { try (value + "\n").write(to: dir.appendingPathComponent("setting"), atomically: true, encoding: .utf8) }
        func setOwner(_ value: String) throws {
            try (value + "\n").write(to: dir.appendingPathComponent(PhoneShellCommand.doubleTapOwnerProperty), atomically: true, encoding: .utf8)
        }

        func start(_ command: [String]) throws {
            process.executableURL = URL(fileURLWithPath: "/bin/sh")
            process.arguments = ["-c", fake + command.joined(separator: " ")]
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            try process.run()
        }
        func disconnect() { try? input.fileHandleForWriting.close() }
        func stopListening() { try? output.fileHandleForReading.close() }
        func waitUntilExit() { process.waitUntilExit() }
        func has(_ file: String) -> Bool { FileManager.default.fileExists(atPath: dir.appendingPathComponent(file).path) }
        func create(_ file: String) throws { try Data().write(to: dir.appendingPathComponent(file)) }
        func hangUp() { kill(process.processIdentifier, SIGHUP) }
        /// Everything it prints until it ends by itself; stdin stays open meanwhile.
        func readAll() -> [String] {
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return String(decoding: data, as: UTF8.self).split(separator: "\n").map(String.init)
        }
        func readLine() -> String {
            var line = Data()
            while let byte = try? output.fileHandleForReading.read(upToCount: 1), byte != Data("\n".utf8) { line += byte }
            return String(decoding: line, as: UTF8.self)
        }
        func run(_ command: [String]) throws -> [String] {
            try start(command)
            return readAll()
        }
        deinit {
            disconnect()
            if process.isRunning { process.terminate() }
            try? FileManager.default.removeItem(at: dir)
        }
    }

    /// One finger contact as `getevent -lt` prints it (hex positions).
    private func contact(at t: Double, for d: Double = 0.06, x: Int = 5000, y: Int = 9000, toX: Int? = nil,
                         toY: Int? = nil) -> [String] {
        func l(_ t: Double, _ k: String, _ v: String) -> String { String(format: "[ %.6f] EV_ABS       %@  %@", t, k, v) }
        var out = [l(t, "ABS_MT_TRACKING_ID", "000057a1"),
                   l(t, "ABS_MT_POSITION_X", String(format: "%08x", x)), l(t, "ABS_MT_POSITION_Y", String(format: "%08x", y)),
                   l(t, "SYN_REPORT", "00000000")]
        if let toY { out += [l(t + d / 2, "ABS_MT_POSITION_Y", String(format: "%08x", toY)), l(t + d / 2, "SYN_REPORT", "00000000")] }
        if let toX { out += [l(t + d / 2, "ABS_MT_POSITION_X", String(format: "%08x", toX)), l(t + d / 2, "SYN_REPORT", "00000000")] }
        return out + [l(t + d, "ABS_MT_TRACKING_ID", "ffffffff"), l(t + d, "SYN_REPORT", "00000000")]
    }

    private static func touches(_ lines: [String]) -> String { "cat <<'X'\n" + lines.joined(separator: "\n") + "\nX\n" }

    /// What the watcher reports for these touches, without its first line (`HELD`).
    private func gestures(_ lines: [String], dumpsys: String = DoubleTapScriptTests.home) throws -> [String] {
        let phone = try Phone(getevent: Self.touches(lines), dumpsys: dumpsys)
        let out = try phone.run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123"))
        #expect(out.first == "HELD")
        return Array(out.dropFirst())
    }

    // MARK: Which touches count

    @Test func twoQuickTapsInOnePlaceAreADoubleTap() throws {
        #expect(try gestures(contact(at: 100) + contact(at: 100.2)) == ["TAP2"])
        // As recorded on the V2437: 42 to 116 ms taps, pairs 0.17 to 0.23 s apart.
        #expect(try gestures(contact(at: 234384.747406, for: 0.116) + contact(at: 234384.979834, for: 0.058)) == ["TAP2"])
        // A third tap does not make a second pair; two pairs are two.
        #expect(try gestures(contact(at: 100) + contact(at: 100.2) + contact(at: 100.4)) == ["TAP2"])
        #expect(try gestures(contact(at: 100) + contact(at: 100.2) + contact(at: 102) + contact(at: 102.2)) == ["TAP2", "TAP2"])
    }

    @Test func otherTouchesAreNot() throws {
        #expect(try gestures(contact(at: 100)).isEmpty)
        #expect(try gestures(contact(at: 100) + contact(at: 100.6)).isEmpty, "too slow")
        #expect(try gestures(contact(at: 100) + contact(at: 100.2, x: 9500)).isEmpty, "two places")
        #expect(try gestures(contact(at: 100, for: 0.5) + contact(at: 100.6)).isEmpty, "a long press")
        #expect(try gestures(contact(at: 100, x: 9000, toX: 2000) + contact(at: 100.2, x: 9000, toX: 2000)).isEmpty, "page swipes")
        #expect(try gestures(contact(at: 100) + contact(at: 100.2, x: 5000, toX: 9000)).isEmpty, "tap, then swipe")
        #expect(try gestures(contact(at: 100) + contact(at: 100.2, y: 13000)).isEmpty, "two places, one above the other")
        let up = { self.contact(at: $0, y: 18000, toY: 9000) }
        #expect(try gestures(up(100) + up(100.2)).isEmpty, "two flicks up")
    }

    // Axis values are only sent when they change, so a second tap may carry no position at all.
    @Test func anUnchangedPositionStillCounts() throws {
        let second = contact(at: 100.2).filter { !$0.contains("POSITION") }
        #expect(try gestures(contact(at: 100) + second) == ["TAP2"])
    }

    @Test func aSecondFingerIsNotADoubleTap() throws {
        let secondFinger = ["[ 100.200000] EV_ABS       ABS_MT_SLOT          00000001"]
        let firstFinger = ["[ 100.400000] EV_ABS       ABS_MT_SLOT          00000000"]
        #expect(try gestures(contact(at: 100) + secondFinger + contact(at: 100.2)).isEmpty)
        // One finger again afterwards works as before.
        #expect(try gestures(contact(at: 100) + secondFinger + contact(at: 100.2) + firstFinger
            + contact(at: 101) + contact(at: 101.2)) == ["TAP2"])
    }

    @Test func theDarkGlassReportsAWakeAndNothingElseLeaksOut() throws {
        let keys = ["[ 100.0] EV_KEY       KEY_WAKEUP           DOWN", "[ 100.1] EV_KEY       KEY_WAKEUP           UP",
                    "[ 100.2] EV_KEY       KEY_NAV_CHART        DOWN"]
        #expect(try gestures(keys) == ["WAKE"])
    }

    // Each word must leave the phone at once, not when the watcher ends.
    @Test(.timeLimit(.minutes(1))) func gesturesAreReportedAsTheyHappen() throws {
        let start = Date()
        let wake = ["[ 101.0] EV_KEY       KEY_WAKEUP           DOWN"]
        let phone = try Phone(getevent: Self.touches(contact(at: 100) + contact(at: 100.2) + wake) + "exec /bin/sleep 30")
        try held(phone)
        #expect(phone.readLine() == "TAP2")
        #expect(phone.readLine() == "WAKE")
        phone.disconnect()
        _ = phone.readAll()
        #expect(Date().timeIntervalSince(start) < 15 && phone.setting == "1")
    }

    // Two quick taps that leave an app (its back arrow, "press Back again") are the app's, although
    // the home screen is in front a moment later. So are two that open one.
    @Test func onlyADoubleTapThatBeginsAndEndsAtHomeCounts() throws {
        let twoTaps = contact(at: 100) + contact(at: 100.2)
        let app = Self.windows("com.example/com.example.MainActivity"), home = Self.windows(Self.launcher)
        #expect(try gestures(twoTaps, dumpsys: Self.dumpsys(app)).isEmpty)
        #expect(try gestures(twoTaps, dumpsys: Self.dumpsys("if [ -e slept ]; then \(app); else \(home); fi")).isEmpty, "opened an app")
        #expect(try gestures(twoTaps, dumpsys: Self.dumpsys("if [ -e asked ]; then \(home); else : > asked; \(app); fi")).isEmpty, "left an app")
        #expect(try gestures(twoTaps, dumpsys: Self.dumpsys(home, awake: false)).isEmpty, "went to sleep")
        // The next pair is judged on its own.
        #expect(try gestures(twoTaps + contact(at: 102) + contact(at: 102.2),
                             dumpsys: Self.dumpsys("if [ -e asked ]; then \(home); else : > asked; \(app); fi")) == ["TAP2"])
    }

    // The first tap may close the app before the second lands, so home counts from the first one on.
    @Test func anAppThatClosesBetweenTheTapsIsNotHome() throws {
        let app = Self.windows("com.example/com.example.MainActivity"), home = Self.windows(Self.launcher)
        let phone = try Phone(getevent: Self.touches(contact(at: 100)) + "/bin/sleep 0.3; : > closed\n" + Self.touches(contact(at: 100.2)),
                              dumpsys: Self.dumpsys("if [ -e closed ]; then \(home); else \(app); fi"))
        #expect(try phone.run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123")) == ["HELD"])
    }

    // Asking costs the phone about 40 ms, so typing and playing must not ask at every touch.
    @Test func quickTouchesInARowAskOnlyOnce() throws {
        let typing = (0..<12).flatMap { contact(at: 100 + 0.15 * Double($0), x: $0 % 2 == 0 ? 2000 : 8000) }
        let phone = try Phone(getevent: Self.touches(typing), dumpsys: "echo x >> asked\n" + Self.home)
        #expect(try phone.run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123")) == ["HELD"])
        let asked = try String(contentsOf: phone.dir.appendingPathComponent("asked"), encoding: .utf8)
        #expect(asked == "x\n")
    }

    // MARK: The setting comes back by itself

    /// Starts the watcher on a silent touch screen and waits until it holds the setting.
    private func held(_ phone: Phone) throws {
        try phone.start(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123"))
        #expect(phone.readLine() == "HELD")
        #expect(phone.setting == "0")
    }

    @Test(.timeLimit(.minutes(1))) func theSettingComesBackWhenTheMacGoesAway() throws {
        // The mirror ended, or Conduit quit or crashed: the watcher's input closes.
        let quiet = try Phone(getevent: "exec /bin/sleep 30")
        try held(quiet)
        quiet.disconnect()
        #expect(quiet.readAll().isEmpty)
        #expect(quiet.setting == "1")
        // The link was lost: adbd also hangs up on it.
        let lost = try Phone(getevent: "exec /bin/sleep 30")
        try held(lost)
        lost.hangUp()
        lost.disconnect()
        #expect(lost.readAll().isEmpty)
        #expect(lost.setting == "1")
    }

    // mksh loses a SIGTERM that arrives while getevent is still being started.
    @Test(.timeLimit(.minutes(1))) func aReaderThatMissesATermSignalStillEnds() throws {
        let start = Date()
        let phone = try Phone(getevent: "trap '' TERM; exec /bin/sleep 30")
        try held(phone)
        phone.disconnect()
        _ = phone.readAll()
        #expect(phone.setting == "1" && Date().timeIntervalSince(start) < 15)
    }

    // Nobody is left to hear `HELD`: the write kills whoever does it, which must not be the script.
    @Test(.timeLimit(.minutes(1))) func aLinkLostWhileStartingStillGivesTheSettingBack() throws {
        let phone = try Phone(getevent: "exec /bin/sleep 30",
                              put: "echo \"$4\" > setting; : > written; while [ ! -e go ]; do /bin/sleep 0.01; done")
        try phone.start(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123"))
        while !phone.has("written") { usleep(5000) }
        #expect(phone.setting == "0")
        phone.hangUp()
        phone.disconnect()
        phone.stopListening()
        try phone.create("go")
        phone.waitUntilExit()
        #expect(phone.setting == "1")
    }

    // Some phones accept a write and do not store it. Saying so keeps the Mac's record.
    @Test func aWriteThatDoesNotStickIsReported() throws {
        let refusal = ["Error: the setting did not change"]
        #expect(try Phone(put: ":").run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123")) == refusal)
        #expect(try Phone(setting: "0", put: ":").run(PhoneShellCommand.giveBackDoubleTap(serialNo: "ABC123")) == refusal)
    }

    @Test(.timeLimit(.minutes(1))) func aNewerWatcherKeepsTheSetting() throws {
        let old = try Phone(getevent: "exec /bin/sleep 30")
        try held(old)
        try old.setOwner("another watcher")
        old.disconnect()
        _ = old.readAll()
        #expect(old.setting == "0", "the older one must not switch it on under the newer one")
    }

    @Test func aTouchScreenThatStopsReportingGivesTheSettingBack() throws {
        let phone = try Phone()
        #expect(try phone.run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123")) == ["HELD"])
        #expect(phone.setting == "1")
    }

    // Without a known touch screen the mirror's own double-click still works.
    @Test(.timeLimit(.minutes(1))) func anUnknownTouchScreenStillHoldsTheSetting() throws {
        let phone = try Phone(devices: "add device 1: /dev/input/event5\n  name:     \"other\"")
        try held(phone)
        phone.disconnect()
        _ = phone.readAll()
        #expect(phone.setting == "1")
    }

    @Test func anotherPhoneIsNeverTouched() throws {
        let other = try Phone(serialNo: "OTHER1")
        #expect(try other.run(PhoneShellCommand.holdDoubleTap(serialNo: "ABC123")) == ["Error: another phone"])
        #expect(other.setting == "1")
        let off = try Phone(setting: "0", serialNo: "OTHER1")
        #expect(try off.run(PhoneShellCommand.giveBackDoubleTap(serialNo: "ABC123")) == ["Error: another phone"])
        #expect(off.setting == "0")
        for bad in ["", "a; reboot", "$(reboot)", "a b", "'"] {
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.holdDoubleTap(serialNo: bad) }
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.giveBackDoubleTap(serialNo: bad) }
        }
    }

    @Test func theMacCanPutItBackToo() throws {
        let phone = try Phone(setting: "0")
        #expect(try phone.run(PhoneShellCommand.giveBackDoubleTap(serialNo: "ABC123")).isEmpty)
        #expect(phone.setting == "1")
        #expect(try Phone(setting: "1").run(PhoneShellCommand.readDoubleTap) == ["ABC123", "1"])
        #expect(DoubleTapReading(output: "ABC123\n1\n") == DoubleTapReading(serialNo: "ABC123", locks: true))
        #expect(DoubleTapReading(output: "ABC123\nnull\n") == DoubleTapReading(serialNo: "ABC123", locks: false))
        #expect(DoubleTapReading(output: "ABC123") == nil)
        #expect(DoubleTapReading(output: "error: device offline\n") == nil)
    }

    // MARK: The home screen check

    @Test func aClickCountsOnlyOnTheAwakeHomeScreenWithTheSettingHeld() throws {
        func home(_ windows: String, awake: Bool = true, setting: String = "0") throws -> Bool {
            let phone = try Phone(setting: setting, dumpsys: Self.dumpsys(windows, awake: awake))
            return GlassEvent.isHome(answer: try phone.run(PhoneShellCommand.homeInFront).joined(separator: "\n"))
        }
        let launcher = Self.windows(Self.launcher), app = Self.windows("com.whatsapp/com.whatsapp.HomeActivity")
        #expect(try home(launcher))
        #expect(try !home(app))
        #expect(try !home(Self.windows(Self.launcher, shade: true)), "the shade is open over it")
        #expect(try !home(Self.windows("com.android.launcher3/com.bbk.launcher2.settings.LauncherSettings")))
        #expect(try !home(Self.windows(Self.launcher + "Settings")))
        #expect(try !home("if [ -e slept ]; then \(app); else \(launcher); fi"), "it opened an app")
        #expect(try !home("if [ -e slept ]; then \(launcher); else \(app); fi"), "it left an app")
        #expect(try !home(launcher, awake: false), "a sleeping phone")
        // Still 1: the launcher is putting the phone to sleep right now. Never touch the panel then.
        #expect(try !home(launcher, setting: "1"))
        #expect(!GlassEvent.isHome(answer: ""))
    }
}

@Suite struct DoubleTapResponseTests {
    @Test func whatEachGestureDoes() {
        #expect(GlassEvent.parse(line: "TAP2") == .doubleTap)
        #expect(GlassEvent.parse(line: "WAKE") == .wake)
        #expect(GlassEvent.parse(line: "Error: no touch screen") == nil)
        // On the glass: the phone has checked that home is in front. Dark glass reports no touches,
        // so this one is lit whatever Conduit believes (the power button lights it silently).
        #expect(GlassEvent.doubleTap.response(panelOff: false) == .darken)
        #expect(GlassEvent.doubleTap.response(panelOff: true) == .darken)
        #expect(GlassEvent.wake.response(panelOff: true) == .light)
        #expect(GlassEvent.wake.response(panelOff: false) == nil)
        // In the mirror: both ways, only on the home screen (a double-click in an app is the app's).
        #expect(GlassEvent.mirrorDoubleClick.response(panelOff: false) == .ifHome(turnOff: true))
        #expect(GlassEvent.mirrorDoubleClick.response(panelOff: true) == .ifHome(turnOff: false))
        #expect(GlassEvent.homeLockUndone.response(panelOff: false) == .darken)
        #expect(GlassEvent.homeLockUndone.response(panelOff: true) == .light)
    }

    @Test func scrcpyLines() {
        #expect(ScrcpyNotice.parse(line: "INFO: \(ScrcpyNotice.doubleClickMarker)") == .doubleClick)
        #expect(ScrcpyNotice.parse(line: "[server] INFO: \(ScrcpyNotice.doubleClickMarker)") == nil)
        #expect(ScrcpyNotice.parse(line: "[server] INFO: Device display turned off") == .panel(on: false))
        #expect(ScrcpyNotice.parse(line: "[server] INFO: Device display turned on") == .panel(on: true))
        #expect(ScrcpyNotice.parse(line: "INFO: Texture: 716x1600") == nil)
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: woke the phone") == .wokePhone)
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: game mode on") == .gameMode(on: true))
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: game mode off") == .gameMode(on: false))
        #expect(ScrcpyNotice.parse(line: "WARN: Game mode request ignored") == nil)
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: pictures 214 ms late") == .picturesLate(214))
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: pictures 0 ms late") == .picturesLate(0))
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: pictures -3 ms late") == nil)
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: pictures x ms late") == nil)
    }
}
