import ConduitHelpers
import Foundation
import Testing

/// Real Android 16 / OriginOS 6 output captured on the V2437 (scripts/probes/results).
enum Fixture {
    static func text(_ name: String, from phone: String = "V2437-OriginOS6") throws -> String {
        let base = try #require(Bundle.module.resourceURL)
        let url = base.appendingPathComponent("Fixtures/\(phone)/\(name)")
        return try String(contentsOf: url, encoding: .utf8)
    }
}

@Suite struct PhoneTaskParserTests {
    @Test func parsesStackListWithDisplaysBoundsVisibilityAndZOrder() throws {
        let tasks = PhoneTaskParser.parse(stackList: try Fixture.text("stack-list-1.txt"))
        // `unknown` tasks are dropped.
        #expect(tasks.map(\.taskId) == [1094, 1093, 1092, 655, 1086])
        let files = try #require(tasks.first)
        #expect(files.component == "com.android.filemanager/com.android.filemanager.FileManagerActivity")
        #expect(files.package == "com.android.filemanager")
        #expect(files.rootTaskId == 1094)
        #expect(files.displayId == 37)
        #expect(files.bounds == PixelRect(left: 754, top: 165, right: 1166, bottom: 897))
        #expect(files.isVisible)
        #expect(files.zOrder == 0)
        let launcher = tasks[2]
        #expect(launcher.rootTaskId == 1091)
        #expect(launcher.zOrder == 2)
        // z-order restarts per display.
        #expect(tasks[3].displayId == 0 && tasks[3].zOrder == 0)
        #expect(tasks[4].isVisible == false && tasks[4].zOrder == 1)
    }

    @Test func boundsFollowAResize() throws {
        let tasks = PhoneTaskParser.parse(stackList: try Fixture.text("stack-list-1-resized.txt"))
        let settings = try #require(tasks.first { $0.taskId == 1093 })
        let files = try #require(tasks.first { $0.taskId == 1094 })
        #expect(settings.bounds == PixelRect(left: 0, top: 0, right: 960, bottom: 1080))
        #expect(files.bounds == PixelRect(left: 960, top: 0, right: 1920, bottom: 1080))
    }

    @Test func dumpsysGivesModesAndTypesButOnlyFromDisplaySections() throws {
        let details = PhoneTaskParser.parse(dumpsysActivities: try Fixture.text("dumpsys-activities-1.txt"))
        // Display #37 roots and child, then display #0; the deeper repeats are ignored.
        #expect(details.map(\.taskId) == [1094, 1093, 1091, 1092, 654, 655, 1086, 2, 4, 3, 5])
        let files = try #require(details.first)
        #expect(files.displayId == 37)
        #expect(files.windowingMode == .freeform)
        #expect(files.activityType == .standard)
        #expect(files.isVisible == true)
        #expect(files.rootTaskId == nil)
        let launcherChild = try #require(details.first { $0.taskId == 1092 })
        #expect(launcherChild.rootTaskId == 1091)
        #expect(details.first { $0.taskId == 1091 }?.activityType == .home)
        #expect(details.first { $0.taskId == 4 }?.windowingMode == .multiWindow)
    }

    @Test func snapshotMergesModesAndPicksPcModeWindows() throws {
        let tasks = PhoneTaskSnapshot.parse(try Fixture.text("pc-mode-snapshot.txt"))
        let onDisplay = tasks.filter { $0.displayId == 91 }
        #expect(onDisplay.map(\.taskId) == [1289, 1288, 1287, 1285])
        #expect(onDisplay[0].windowingMode == .freeform)
        #expect(onDisplay[2].windowingMode == .fullscreen)
        #expect(onDisplay[3].rootActivityType == .home)
        // The desktop and vivo's home task are not windows.
        let windows = PcModeTasks.windows(in: tasks, display: 91)
        #expect(windows.map(\.package) == ["com.android.filemanager", "com.android.settings"])
        #expect(PcModeTasks.windows(in: tasks, display: 0).map(\.package) == ["com.example.chat"])
    }

    @Test func windowsOpenInACascadeOnTheDesktop() throws {
        func task(_ component: String, _ mode: TaskWindowingMode?) throws -> PhoneTask {
            PhoneTask(taskId: 1, rootTaskId: 1, displayId: 8, component: component,
                      bounds: try #require(PixelRect(left: 0, top: 0, right: 1280, bottom: 768)),
                      isVisible: true, zOrder: 0, windowingMode: mode)
        }
        let desktop = try task(PcModeTasks.desktopComponent, .fullscreen)
        #expect(PcModeTasks.cascade(in: [desktop], display: 8, index: 0) == PixelRect(left: 154, top: 46, right: 794, bottom: 599))
        #expect(PcModeTasks.cascade(in: [desktop], display: 8, index: 6) == PcModeTasks.cascade(in: [desktop], display: 8, index: 0))
        for index in 0..<6 {
            let place = try #require(PcModeTasks.cascade(in: [desktop], display: 8, index: index))
            #expect(place.right <= 1280 && place.bottom <= 768)
        }
        #expect(PcModeTasks.cascade(in: [desktop], display: 9, index: 0) == nil)
    }

    /// Linux: `an_old_phone_shows_what_became_of_the_apps`.
    @Test func anOldPhoneShowsWhatBecameOfTheApps() throws {
        func task(_ package: String, _ display: Int, _ mode: TaskWindowingMode?) throws -> PhoneTask {
            PhoneTask(taskId: 1, rootTaskId: 1, displayId: display, component: "\(package)/\(package).Main",
                      bounds: try #require(PixelRect(left: 0, top: 0, right: 1280, bottom: 768)),
                      isVisible: true, zOrder: 0, windowingMode: mode, rootActivityType: .standard)
        }
        var phone = OldPhoneWindows()
        #expect(phone.polled([try task("a.music", 0, .fullscreen)], display: 8) == [])
        // It was open on the phone: that says nothing about windows, and is told once.
        phone.opening("a.music")
        #expect(phone.polled([try task("a.music", 8, .fullscreen)], display: 8) == [.cameFullScreen])
        #expect(phone.polled([try task("a.music", 8, .fullscreen)], display: 8) == [])
        phone.opening("a.clock")
        #expect(phone.polled([try task("a.clock", 8, .freeform), try task("a.music", 8, .fullscreen)], display: 8) == [.windows])
        // Closed and opened again it is a window; brought over once more it is told once more.
        phone.opening("a.music")
        #expect(phone.polled([try task("a.music", 8, .freeform), try task("a.clock", 0, .fullscreen)], display: 8) == [])
        phone.opening("a.clock")
        #expect(phone.polled([try task("a.clock", 8, .fullscreen)], display: 8) == [.cameFullScreen])

        phone = OldPhoneWindows()
        phone.opening("a.clock")
        #expect(phone.polled([try task("a.clock", 8, nil)], display: 8) == [])
        #expect(phone.polled([try task("a.clock", 8, .fullscreen)], display: 8) == [.fullScreenOnly])
        #expect(phone.polled([try task("a.clock", 8, .fullscreen)], display: 8) == [])
        #expect(phone.polled([try task("a.clock", 8, .freeform)], display: 8) == [.windows])
    }

    @Test func launchTrampolineIsNeverAWindow() throws {
        // The trampoline task on top of display 91 for one poll, before it finishes. It has no
        // dumpsys detail, so only the component filter keeps it out.
        let trampoline = """
        RootTask id=1290 bounds=[1040,180][1452,912] displayId=91 userId=0
          taskId=1290: com.conduit.companion/com.conduit.companion.DesktopLaunchActivity bounds=[1040,180][1452,912] userId=0 visible=true topActivity=ComponentInfo{com.conduit.companion/com.conduit.companion.DesktopLaunchActivity}

        """
        let tasks = PhoneTaskSnapshot.parse(trampoline + (try Fixture.text("pc-mode-snapshot.txt")))
        let top = try #require(tasks.first { $0.displayId == 91 })
        #expect(top.component == PcModeTasks.launchTrampolineComponent)
        #expect(top.zOrder == 0)
        #expect(top.windowingMode == nil)
        let windows = PcModeTasks.windows(in: tasks, display: 91)
        #expect(windows.map(\.package) == ["com.android.filemanager", "com.android.settings"])
        #expect(!windows.contains { $0.component == PcModeTasks.launchTrampolineComponent })
    }

    @Test func snapshotWithoutMarkerFallsBackToTheStackList() throws {
        let tasks = PhoneTaskSnapshot.parse(try Fixture.text("stack-list-1.txt"))
        #expect(tasks.count == 5)
        #expect(tasks.allSatisfy { $0.windowingMode == nil })
    }

    /// The words of Android 11 (`ActivityManager.StackInfo.toString`).
    @Test func android11SaysStack() throws {
        let text = """
        Stack id=44 bounds=[0,0][1280,720] displayId=5 userId=0
          taskId=44: com.android.settings/com.android.settings.Settings bounds=[0,0][1280,720] userId=0 visible=true topActivity=ComponentInfo{com.android.settings/com.android.settings.Settings}
        \(PhoneTaskSnapshot.marker)
        """
        let tasks = try PhoneTaskSnapshot.parseChecked(text)
        #expect(tasks.map(\.taskId) == [44])
        #expect(PcModeTasks.windows(in: tasks, display: 5).map(\.package) == ["com.android.settings"])
        #expect(PhoneShellCommand.taskSnapshot[0].contains("^(RootTask|Stack) "))
    }

    /// PC Mode on a Galaxy J6 (ArrowOS 11) with two windows side by side. The Linux app reads the same file.
    @Test func android11DesktopWithTwoWindows() throws {
        let tasks = try PhoneTaskSnapshot.parseChecked(try Fixture.text("pcmode-tasks.txt", from: "Android11"))
        let windows = PcModeTasks.windows(in: tasks, display: 6)
        #expect(windows.map(\.taskId) == [252, 251])
        #expect(windows.map(\.package) == ["com.android.deskclock", "com.android.settings"])
        #expect(windows.map(\.bounds.width) == [1146, 765])
        #expect(windows.allSatisfy { $0.windowingMode == .freeform && $0.rootActivityType == .standard })
        // The empty halves of Android 11's split screen are no windows, and neither is the home screen.
        #expect(PcModeTasks.windows(in: tasks, display: 0).allSatisfy { $0.package == "com.conduit.companion" })
        #expect(tasks.first { $0.taskId == 249 }?.rootActivityType == .home)
    }

    @Test func malformedLinesAreSkipped() {
        let text = """
        RootTask id=x bounds=[0,0][10,10] displayId=3 userId=0
          taskId=9: com.a.b/.Main bounds=[0,0][10,10] userId=0 visible=true
        RootTask id=7 bounds=[0,0][10,10] displayId=3 userId=0
          taskId=8: com.a.b/.Main bounds=[0,0][0,10] userId=0 visible=true
          taskId=10: com.a.b/.Ma$(in) bounds=[0,0][10,10] userId=0 visible=true
          taskId=11: com.a.b;reboot/.Main bounds=[0,0][10,10] userId=0 visible=true
          taskId=12: com.a.b/.Main bounds=[-20,5][300,400] userId=0 visible=false
        """
        let tasks = PhoneTaskParser.parse(stackList: text)
        #expect(tasks.map(\.taskId) == [12])
        #expect(tasks.first?.bounds.width == 320)
    }
}

@Suite struct PhoneOutputParserTests {
    @Test func parsesScrcpyNewDisplayLines() throws {
        let lines = try Fixture.text("scrcpy-new-display.txt").split(separator: "\n").map(String.init)
        #expect(VirtualDisplayInfo.parse(line: lines[0]) == VirtualDisplayInfo(width: 1920, height: 1080, dpi: 160, displayId: 37))
        #expect(VirtualDisplayInfo.parse(line: lines[2])?.displayId == 41)
        for bad in ["INFO: New display: 1920x1080 (id=3)", "New display: 0x1080/160 (id=3)",
                    "New display: 1920x1080/160 (id=)", "Renderer: metal"] {
            #expect(VirtualDisplayInfo.parse(line: bad) == nil, "\(bad)")
        }
    }

    @Test func parsesLauncherComponentsForTheRequestedPackageOnly() throws {
        let blocks = try Fixture.text("resolve-activity.txt").components(separatedBy: "priority=").dropFirst()
        let settings = "priority=" + blocks[blocks.startIndex]
        let files = "priority=" + blocks[blocks.startIndex + 1]
        #expect(LauncherComponent.parse(resolveActivityOutput: settings, package: "com.android.settings") == "com.android.settings/.Settings")
        #expect(LauncherComponent.parse(resolveActivityOutput: files, package: "com.android.filemanager")
            == "com.android.filemanager/.FileManagerActivity")
        #expect(LauncherComponent.parse(resolveActivityOutput: settings, package: "com.android.filemanager") == nil)
        #expect(LauncherComponent.parse(resolveActivityOutput: "No activity found", package: "com.a.b") == nil)
        #expect(LauncherComponent.parse(resolveActivityOutput: "com.a.b/.Main$Inner", package: "com.a.b") == nil)
    }

    @Test func parsesDisplayWindowingModeReplies() throws {
        let replies = try Fixture.text("shell-replies.txt")
        let lines = replies.split(separator: "\n").map(String.init).filter { $0.hasPrefix("display windowing") }
        #expect(DisplayWindowingMode.parse(reply: lines[0])?.mode == .freeform)
        #expect(DisplayWindowingMode.parse(reply: lines[0])?.displayId == 50)
        #expect(DisplayWindowingMode.parse(reply: lines[1])?.mode == .fullscreen)
        #expect(DisplayWindowingMode.parse(reply: "Unknown command") == nil)
    }

    @Test func mapsVirtualDisplaysToSurfaceFlingerIds() throws {
        let map = SurfaceFlingerDisplays.parse(try Fixture.text("sf-layer-filters.txt"))
        #expect(map[59] == 11_529_215_048_342_103_914)
        let grep = SurfaceFlingerDisplays.parse(try Fixture.text("sf-displays-grep.txt"))
        #expect(grep[91] == 11_529_215_047_526_643_762)
        #expect(grep[0] == 4_627_039_422_300_187_648)
        #expect(grep.count == 2)
    }

    @Test func parsesMediaVolume() throws {
        #expect(MediaVolume.parse(try Fixture.text("volume-get.txt")) == MediaVolume(level: 7, min: 0, max: 15))
        #expect(MediaVolume.parse("java.lang.IllegalArgumentException: Unknown argument --adjust") == nil)
        #expect(MediaVolume.parse("[V] volume is 20 in range [0..15]") == nil)
    }
}

@Suite struct InnerClassTaskTests {
    /// Android 14's own words for a Wi-Fi page that an app opened.
    @Test func aSettingsPageIsAWindowLikeAnyOther() throws {
        let page = "com.android.settings/com.android.settings.Settings$WifiSettingsActivity"
        let text = """
        RootTask id=10 bounds=[0,0][1080,2340] displayId=6 userId=0
          taskId=10: \(page) bounds=[0,0][1080,2340] userId=0 visible=true topActivity=ComponentInfo{\(page)}
        RootTask id=11 bounds=[0,0][1080,2340] displayId=6 userId=0
          taskId=11: com.android.settings/com.android.settings.Settings bounds=[0,0][1080,2340] userId=0 visible=true
        """
        let tasks = PhoneTaskParser.parse(stackList: text)
        #expect(tasks.map(\.taskId) == [10, 11])
        #expect(tasks.first?.component == page && tasks.first?.package == "com.android.settings")
    }

    @Test func itsNameReachesTheShellOnlyInQuotes() throws {
        let page = "com.android.settings/com.android.settings.Settings$WifiSettingsActivity"
        let target = PhoneShellCommand.RaiseTarget(component: page, taskId: 10, bounds: PixelRect(left: 0, top: 0, right: 10, bottom: 10))
        for tokens in try [PhoneShellCommand.raise(target, display: 6), PhoneShellCommand.desktopToFront(display: 6, raising: [target])] {
            #expect(tokens.filter { $0.contains("$") } == ["'\(page)'"])
        }
        for bad in ["com.a.b/.Main$(reboot)", "com.a.b/.Main$X'", "com.a.b/.Main$X;reboot"] {
            #expect(throws: PhoneShellCommand.Failure.self) {
                try PhoneShellCommand.raise(.init(component: bad, taskId: 10, bounds: nil), display: 6)
            }
        }
    }
}

@Suite struct LauncherCacheTests {
    @Test func everyPhoneHasItsOwn() {
        var cache = LauncherCache()
        cache["A", "com.android.camera"] = "com.android.camera/.VivoCamera"
        #expect(cache["B", "com.android.camera"] == nil)
        cache["B", "com.android.camera"] = "com.android.camera/.Camera"
        #expect(cache["A", "com.android.camera"] == "com.android.camera/.VivoCamera")
        #expect(cache.forget("A") && !cache.forget("A"), "nothing to look up again: no second try")
        #expect(cache["A", "com.android.camera"] == nil && cache["B", "com.android.camera"] == "com.android.camera/.Camera")
    }
}

@Suite struct AndroidNameTests {
    @Test func validatesPackagesAndComponents() {
        #expect(AndroidName.isValidComponent("com.android.settings/.Settings"))
        #expect(AndroidName.isValidComponent("com.conduit.companion/com.conduit.companion.DesktopActivity"))
        for bad in ["com.android.settings", "com.a/", "/.Main", "com.a.b/.", "com.a.b/..Main", "com.a.b/.Ma in",
                    "com.a.b/.Main$X", "com.a.b/.Main;reboot", "com.a.b/.Main/x", "com/.Main", "com.a.b/.9Main"] {
            #expect(!AndroidName.isValidComponent(bad), "\(bad)")
            #expect(AndroidName.isListedComponent(bad) == (bad == "com.a.b/.Main$X"), "\(bad)")
        }
        for bad in ["com.a.b/.Main$", "com.a.b/.Main$X'", "com.a.b/.Main$(reboot)", "com.a$b.c/.Main", "com.a.b/$X", "com.a.b/.Main${IFS}x"] {
            #expect(!AndroidName.isListedComponent(bad), "\(bad)")
        }
        #expect(AndroidName.package(ofComponent: "com.a.b/.Main$X") == "com.a.b")
        #expect(AndroidName.package(ofComponent: "com.a.b/.Main") == "com.a.b")
        #expect(AndroidName.isValidPackage("com.spotify.music"))
        #expect(!AndroidName.isValidPackage("com..a"))
    }
}

@Suite struct ScrcpyOutputTests {
    @Test func scannerJoinsChunksAndStripsLineEndings() {
        var s = ScrcpyLineScanner()
        #expect(s.feed(Data("[server] INFO: New disp".utf8)).isEmpty)
        #expect(s.feed(Data("lay: 1920x1080/160 (id=7)\r\nINFO: x\n".utf8))
            == ["[server] INFO: New display: 1920x1080/160 (id=7)", "INFO: x"])
        #expect(s.feed(Data("tail".utf8)).isEmpty)
    }

    @Test func scannerDropsOversizedLinesWhole() {
        var s = ScrcpyLineScanner()
        let long = Data(repeating: 0x41, count: ScrcpyLineScanner.maxLineBytes + 10)
        #expect(s.feed(long).isEmpty)
        #expect(s.feed(Data("more\nnext\n".utf8)) == ["next"])
    }

    @Test func summaryIgnoresIconNoise() {
        let text = """
        ERROR: Could not open icon image: /usr/local/share/icons/hicolor/256x256/apps/scrcpy.png
        ERROR: Could not load icon
        INFO: Renderer: metal
        """
        #expect(ScrcpyLog.summary(of: text) == "INFO: Renderer: metal")
        #expect(ScrcpyLog.summary(of: text + "\nERROR: Device disconnected\nINFO: bye") == "ERROR: Device disconnected")
        #expect(ScrcpyLog.summary(of: "ERROR: Could not load icon\n") == nil)
        // Its last line alone ("Demuxer error") helps nobody. The lines come in any order.
        let locked = """
        ERROR: Demuxer error
        [server] ERROR: On Android 11, audio capture must be started in the foreground, make sure that the device is unlocked when starting scrcpy.
        """
        #expect(ScrcpyLog.summary(of: locked) == ScrcpyLog.lockedPhoneKeepsSound)
        // A mirror goes on without the sound; when it ends later, that has its own reason.
        #expect(ScrcpyLog.summary(of: locked + "\nERROR: Device disconnected") == "ERROR: Device disconnected")
        let window = "[server] ERROR: On Android 11, audio capture must be started in the foreground, make sure…\nWARN: Device disconnected"
        #expect(ScrcpyLog.summary(of: window) == "WARN: Device disconnected")
        // Unplugged (or the phone-side server killed): the "disconnected" icon fails to load too.
        let unplugged = text + """

        WARN: Device disconnected
        ERROR: Could not open icon image: /usr/local/share/icons/hicolor/256x256/apps/disconnected.png
        ERROR: Could not load disconnected icon
        """
        #expect(ScrcpyLog.summary(of: unplugged) == "WARN: Device disconnected")
        #expect(!ScrcpyLog.isNoise("ERROR: Could not load the video codec"))
        // Conduit's own doing: a controller works in the front window only.
        #expect(ScrcpyLog.isNoise("WARN: Could not allow joystick background events"))
    }
}
