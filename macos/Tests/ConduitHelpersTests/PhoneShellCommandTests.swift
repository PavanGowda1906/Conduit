import ConduitHelpers
import Foundation
import Testing

@Suite struct PhoneShellCommandTests {
    @Test func launchFocusAndDesktopUseCmdActivity() throws {
        #expect(try PhoneShellCommand.launch(component: "com.android.settings/.Settings", display: 37, windowingMode: .freeform) == [
            "cmd", "activity", "start-activity", "--display", "37", "--windowingMode", "5", "-n", "com.android.settings/.Settings",
        ])
        #expect(try PhoneShellCommand.focus(component: "com.a.b/.Main", display: 0) == [
            "cmd", "activity", "start-activity", "--display", "0", "-n", "com.a.b/.Main",
        ])
        #expect(try PhoneShellCommand.showDesktop(display: 91).last == "com.conduit.companion/.DesktopActivity")
    }

    @Test func batchesResizesIntoOneShellCall() throws {
        let left = try #require(PixelRect(left: 0, top: 0, right: 960, bottom: 1080))
        let right = try #require(PixelRect(left: 960, top: 0, right: 1920, bottom: 1080))
        #expect(try PhoneShellCommand.resize([(1093, left), (1094, right)]) == [
            "cmd", "activity", "task", "resize", "1093", "0", "0", "960", "1080", ";",
            "cmd", "activity", "task", "resize", "1094", "960", "0", "1920", "1080",
        ])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.resize([]) }
        let many = Array(repeating: (taskId: 5, bounds: left), count: PhoneShellCommand.maxResizeBatch + 1)
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.resize(many) }
        let offscreen = try #require(PixelRect(left: -10, top: 0, right: 100, bottom: 100))
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.resize([(5, offscreen)]) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.resize([(0, left)]) }
    }

    @Test func rejectsOutOfRangeIdsAndUnsafeNames() {
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.close(rootTaskId: -1) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.key(.back, display: -2) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setDisplayWindowingMode(display: Int(Int32.max) + 1, .freeform) }
        for bad in ["com.a.b/.Main;reboot", "com.a.b/.Main $(id)", "com.a.b", "com.a.b/.Ma$in"] {
            #expect(throws: PhoneShellCommand.Failure.self, "\(bad)") {
                try PhoneShellCommand.launch(component: bad, display: 3, windowingMode: .freeform)
            }
        }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.resolveLauncher(package: "com.a;b") }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.putGlobal(.enableFreeformSupport, -1) }
    }

    @Test func otherCommandsAreExact() throws {
        #expect(try PhoneShellCommand.close(rootTaskId: 1094) == ["cmd", "activity", "stack", "remove", "1094"])
        #expect(try PhoneShellCommand.makeResizeable(taskId: 7) == ["cmd", "activity", "task", "resizeable", "7", "2"])
        #expect(try PhoneShellCommand.key(.back, display: 37) == ["input", "-d", "37", "keyevent", "4"])
        // Mirror Mode shortcuts: Home, Recents (KEYCODE_APP_SWITCH) and volume on the main display.
        #expect(try PhoneShellCommand.key(.home, display: 0) == ["input", "-d", "0", "keyevent", "3"])
        #expect(try PhoneShellCommand.key(.appSwitch, display: 0) == ["input", "-d", "0", "keyevent", "187"])
        #expect(try PhoneShellCommand.key(.volumeUp, display: 0) == ["input", "-d", "0", "keyevent", "24"])
        #expect(try PhoneShellCommand.key(.volumeDown, display: 5) == ["input", "-d", "5", "keyevent", "25"])
        #expect(PhoneShellCommand.screencapMainDisplayExecOut == ["exec-out", "screencap", "-p"])
        #expect(try PhoneShellCommand.setDisplayWindowingMode(display: 51, .fullscreen)
            == ["cmd", "window", "set-display-windowing-mode", "-d", "51", "1"])
        #expect(try PhoneShellCommand.getDisplayWindowingMode(display: 51) == ["cmd", "window", "get-display-windowing-mode", "-d", "51"])
        #expect(try PhoneShellCommand.resolveLauncher(package: "com.android.settings").last == "com.android.settings")
        #expect(PhoneShellCommand.getGlobal(.enableFreeformSupport) == ["settings", "get", "global", "enable_freeform_support"])
        #expect(try PhoneShellCommand.putGlobal(.enableFreeformSupport, 1) == ["settings", "put", "global", "enable_freeform_support", "1"])
        #expect(PhoneShellCommand.deleteGlobal(.enableFreeformSupport) == ["settings", "delete", "global", "enable_freeform_support"])
        #expect(try PhoneShellCommand.insertGlobal(.forceDesktopModeOnExternalDisplays, 0) == [
            "content", "insert", "--uri", "content://settings/global",
            "--bind", "name:s:force_desktop_mode_on_external_displays", "--bind", "value:s:0",
        ])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.insertGlobal(.enableFreeformSupport, -1) }
        #expect(PhoneShellCommand.screencapExecOut(surfaceFlingerId: 11_529_215_047_526_643_762)
            == ["exec-out", "screencap", "-d", "11529215047526643762", "-p"])
        #expect(try PhoneShellCommand.setMediaVolume(7) == ["cmd", "audio", "set-volume", "3", "7"])
        #expect(try PhoneShellCommand.setMediaVolume(0).last == "0")
        for bad in [-1, 1_001] {
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.setMediaVolume(bad) }
        }
        #expect(PhoneShellCommand.displayPowerReset.last?.hasSuffix("done; cmd display power-reset 0") == true)
        #expect(try PhoneShellCommand.startDesktop(display: 137) == [
            "cmd", "activity", "start-activity", "--display", "137", "--activityType", "2", "-n", "com.conduit.companion/.DesktopActivity",
        ])
        #expect(try PhoneShellCommand.ignoreOrientationRequests(display: 137)
            == ["cmd", "window", "set-ignore-orientation-request", "-d", "137", "true"])
        #expect(try PhoneShellCommand.putGlobal(.forceDesktopModeOnExternalDisplays, 0)
            == ["settings", "put", "global", "force_desktop_mode_on_external_displays", "0"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.startDesktop(display: -1) }
    }

    @Test func snapshotCommandCarriesTheParserMarker() {
        #expect(PhoneShellCommand.taskSnapshot.count == 1)
        #expect(PhoneShellCommand.taskSnapshot[0].contains(PhoneTaskSnapshot.marker))
        #expect(!PhoneShellCommand.taskSnapshot[0].contains("am "))
    }

    @Test func launchWithBoundsUsesTheTrampolineContract() throws {
        #expect(try PhoneShellCommand.launchWithBounds(package: "com.android.filemanager", display: 139, bounds: nil) == [
            "cmd", "activity", "start-activity", "--display", "139", "-n", "com.conduit.companion/.DesktopLaunchActivity",
            "--es", "conduit.package", "com.android.filemanager",
        ])
        let bounds = try #require(PixelRect(left: 0, top: 0, right: 1276, bottom: 1504))
        #expect(try PhoneShellCommand.launchWithBounds(package: "org.mozilla.firefox", display: 139, bounds: bounds) == [
            "cmd", "activity", "start-activity", "--display", "139", "-n", "com.conduit.companion/.DesktopLaunchActivity",
            "--es", "conduit.package", "org.mozilla.firefox",
            "--ei", "conduit.left", "0", "--ei", "conduit.top", "0", "--ei", "conduit.right", "1276", "--ei", "conduit.bottom", "1504",
        ])
        // The short component the Mac sends is the full one the task list reports.
        #expect(PhoneShellCommand.launchTrampolineComponent.replacingOccurrences(of: "/.", with: "/com.conduit.companion.")
            == PcModeTasks.launchTrampolineComponent)
    }

    @Test func focusLauncherMatchesTheTrampolineIntentShape() throws {
        #expect(try PhoneShellCommand.focusLauncher(component: "org.mozilla.firefox/org.mozilla.fenix.HomeActivity", display: 139) == [
            "cmd", "activity", "start-activity", "--display", "139", "-a", "android.intent.action.MAIN",
            "-c", "android.intent.category.LAUNCHER", "-n", "org.mozilla.firefox/org.mozilla.fenix.HomeActivity",
        ])
        // focus and showDesktop keep their Checkpoint 2 tokens.
        #expect(try PhoneShellCommand.focus(component: "com.a.b/.Main", display: 5) == [
            "cmd", "activity", "start-activity", "--display", "5", "-n", "com.a.b/.Main",
        ])
        #expect(try PhoneShellCommand.showDesktop(display: 91) == [
            "cmd", "activity", "start-activity", "--display", "91", "-n", "com.conduit.companion/.DesktopActivity",
        ])
    }

    @Test func launchWindowAsksForAWindowWithTheIntentOfTheRaises() throws {
        #expect(try PhoneShellCommand.launchWindow(component: "com.a.b/.Main", display: 8)
            == PhoneShellCommand.focusLauncher(component: "com.a.b/.Main", display: 8) + ["--windowingMode", "5"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.launchWindow(component: "evil;x", display: 8) }
    }

    @Test func launchWithBoundsAndFocusLauncherRejectBadInput() throws {
        for bad in ["com.a;b", "com", "com..a", "com.a/.B", "1com.a", "com.a b", "com.a$(id)", ""] {
            #expect(throws: PhoneShellCommand.Failure.self, "\(bad)") {
                try PhoneShellCommand.launchWithBounds(package: bad, display: 139, bounds: nil)
            }
        }
        let negative = try #require(PixelRect(left: -4, top: 0, right: 1276, bottom: 1504))
        #expect(throws: PhoneShellCommand.Failure.self) {
            try PhoneShellCommand.launchWithBounds(package: "org.mozilla.firefox", display: 139, bounds: negative)
        }
        let above = try #require(PixelRect(left: 0, top: -1, right: 1276, bottom: 1504))
        #expect(throws: PhoneShellCommand.Failure.self) {
            try PhoneShellCommand.launchWithBounds(package: "org.mozilla.firefox", display: 139, bounds: above)
        }
        for display in [-1, Int(Int32.max) + 1] {
            #expect(throws: PhoneShellCommand.Failure.self) {
                try PhoneShellCommand.launchWithBounds(package: "org.mozilla.firefox", display: display, bounds: nil)
            }
            #expect(throws: PhoneShellCommand.Failure.self) {
                try PhoneShellCommand.focusLauncher(component: "com.a.b/.Main", display: display)
            }
        }
        for bad in ["com.a.b", "com.a.b/.Main;reboot", "com.a.b/.Ma$in", "com.a.b/"] {
            #expect(throws: PhoneShellCommand.Failure.self, "\(bad)") {
                try PhoneShellCommand.focusLauncher(component: bad, display: 139)
            }
        }
    }
}

/// Audit 4.2: the one refusal-line check shared by every adb shell caller.
@Suite struct PhoneSystemCommandTests {
    /// Runs a line where every phone command only says what it was asked.
    private func on(_ sdk: String, setting: String = "", _ tokens: [String]) throws -> String {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", """
            getprop() { echo '\(sdk)'; }; cmd() { echo cmd "$@"; }; svc() { echo svc "$@"; }
            settings() { case $1 in get) echo '\(setting)';; put) echo put $3 $4;; esac; }
            \(tokens.joined(separator: " "))
            """]
        let out = Pipe()
        p.standardOutput = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "\n", with: "; ")
    }

    @Test func quickSettingsFitThePhonesAndroid() throws {
        for (sdk, toggle, isOn, asks) in [
            ("36", .wifi, true, "cmd wifi set-wifi-enabled enabled"),
            ("30", .wifi, false, "cmd wifi set-wifi-enabled disabled"),
            ("29", .wifi, false, "svc wifi disable"),
            ("", .wifi, true, "cmd wifi set-wifi-enabled enabled"),
            ("30", .location, true, "cmd location set-location-enabled true"),
            ("29", .location, false, "put location_mode 0"),
            ("28", .location, false, "put location_providers_allowed -gps; put location_providers_allowed -network"),
        ] as [(String, PhoneSystemToggle, Bool, String)] {
            #expect(try on(sdk, PhoneSystemCommand.set(toggle, on: isOn)) == asks)
        }
        for (sdk, setting, says) in [("36", "0", "location=cmd location is-location-enabled"), ("30", "0", "location=false"),
                                     ("30", "3", "location=true"), ("29", "0", "location=false"),
                                     ("29", "3", "location=true"), ("28", "gps,network", "location=true"), ("28", "", "location=false")] {
            #expect(try on(sdk, setting: setting, PhoneSystemCommand.read) == says)
        }
    }

    /// Android 13 and 14 say nothing and stay loud.
    @Test func aRingerThatDoesNotFollowIsToldApart() throws {
        let asked = "cmd audio set-ringer-mode SILENT"
        #expect(try on("36", setting: "2", PhoneSystemCommand.setRinger(.silent)) == asked)
        #expect(try on("33", setting: "0", PhoneSystemCommand.setRinger(.silent)) == asked)
        #expect(try on("34", setting: "2", PhoneSystemCommand.setRinger(.silent)) == asked + "; No shell command implementation.")
    }

    /// Android 12 has only the silent `svc`, and 11 refuses it.
    @Test func bluetoothThatDoesNotFollowIsToldApart() throws {
        let off = PhoneSystemCommand.set(.bluetooth, on: false), on_ = PhoneSystemCommand.set(.bluetooth, on: true)
        #expect(try on("33", setting: "1", off) == "cmd bluetooth_manager disable")
        #expect(try on("31", setting: "0", off) == "")
        #expect(try on("31", setting: "1", on_) == "")
        #expect(try on("30", setting: "1", off) == "No shell command implementation.")
    }

    /// What Android 14 prints, in this order, for an activity that an update took away.
    @Test func aMissingActivityIsRecognised() throws {
        let sentence = "Error: Activity class {com.android.settings/com.android.settings.Nope} does not exist."
        let output = "Starting: Intent { cmp=com.android.settings/.Nope }\nError type 3\n\(sentence)\n"
        #expect(PhoneShellOutput.isMissingActivity(try #require(PhoneShellOutput.refusal(in: output))))
        #expect(PhoneShellOutput.isMissingActivity(sentence))
        #expect(!PhoneShellOutput.isMissingActivity("Error: the phone panel is still off"))
        #expect(!PhoneShellOutput.isMissingActivity("Unknown command: set_dnd"))
    }

    @Test func anOlderAndroidSaysItHasNoSuchCommand() {
        for line in ["No shell command implementation.", "cmd: Can't find service: bluetooth_manager", "Unknown command: set_dnd",
                     "Unknown command: set-display-windowing-mode"] {
            #expect(PhoneShellOutput.refusal(in: line).map(PhoneShellOutput.isUnknown) == true)
        }
        let no = "Security exception: Uid 2000 does not have access to wifi commands"
        #expect(PhoneShellOutput.refusal(in: no) == no && !PhoneShellOutput.isUnknown(no))
    }
}

@Suite struct PhoneShellOutputTests {
    @Test func findsTheFirstRefusalLine() {
        #expect(PhoneShellOutput.refusal(in: "ok\nError: no such display\n") == "Error: no such display")
        #expect(PhoneShellOutput.refusal(in: "Unknown command: power-reset") == "Unknown command: power-reset")
        #expect(PhoneShellOutput.refusal(in: "  java.lang.SecurityException: denied") == "java.lang.SecurityException: denied")
        #expect(PhoneShellOutput.refusal(in: "Success\n") == nil)
        #expect(PhoneShellOutput.refusal(in: "") == nil)
    }
}
