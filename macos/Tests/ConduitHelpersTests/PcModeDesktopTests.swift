import ConduitHelpers
import Testing

@Suite struct PcModeDesktopTests {
    /// What the phone reads: `DesktopStyle.parse` in the companion.
    @Test func aPictureIsSentInFiveColours() throws {
        #expect(try PhoneShellCommand.styleDesktop(display: 9, .blue) == [
            "cmd", "activity", "broadcast", "-a", "com.conduit.companion.action.DESKTOP_STYLE", "-p", "com.conduit.companion",
            "--ei", "display", "9", "--es", "colors", "0e2238,2c6c9e,154a78,081626,e9b98f",
        ])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.styleDesktop(display: -1, .blue) }
        for w in PcModeWallpaper.allCases where w != .clock { #expect(w.colors?.count == 5, "\(w)") }
    }

    /// The phone keeps one look, for one display. One for a display nobody has leaves this one with its own.
    @Test func theClockComesBackWithoutANewDesktop() throws {
        let words = try PhoneShellCommand.styleDesktop(display: 9, .clock)
        let display = try #require(words.firstIndex(of: "display").map { words[$0 + 1] })
        #expect(display == String(Int32.max))
        #expect(words.last?.split(separator: ",").count == 5)
    }

    @Test func recentAppsAreLatestFirstAndLimited() {
        var r = RecentApps(["a.b", "bad name", "c.d"])
        #expect(r.packages == ["a.b", "c.d"])
        r.opened("c.d")
        r.opened("x y")
        #expect(r.packages == ["c.d", "a.b"])
        for i in 0..<20 { r.opened("app.n\(i)") }
        #expect(r.packages.count == RecentApps.maxCount)
        #expect(r.packages.first == "app.n19")
    }

    @Test func appsAreGroupedByTheirNames() {
        func of(_ label: String, _ package: String, system: Bool = false, game: Bool = false) -> AppCategory {
            .of(label: label, package: package, isSystem: system, isGame: game)
        }
        #expect(of("WhatsApp", "com.whatsapp") == .communication)
        #expect(of("Instagram", "com.instagram.android") == .social)
        #expect(of("Photos", "com.google.android.apps.photos") == .media)
        #expect(of("Chrome", "com.android.chrome", system: true) == .internet)
        #expect(of("Settings", "com.android.settings", system: true) == .tools)
        #expect(of("Subway Surfers", "com.kiloo.subwaysurf") == .other)
        #expect(of("Subway Surfers", "com.kiloo.subwaysurf", game: true) == .games)
        #expect(of("Thing", "org.thing", system: true) == .system)
        #expect(AppCategory.shopping.title == "Shopping & Money")
    }

    @Test func onlyAppsWithAWindowOpenFromANotification() throws {
        let open = PhoneTask(taskId: 4, rootTaskId: 4, displayId: 9, component: "com.hidden/.Main",
                             bounds: try #require(PixelRect(left: 0, top: 0, right: 10, bottom: 10)), isVisible: true, zOrder: 0)
        #expect(PcModeLaunch.canOpen("com.chat", listed: true, windows: []))
        #expect(!PcModeLaunch.canOpen("com.android.providers.downloads.ui", listed: false, windows: []))
        #expect(PcModeLaunch.canOpen("com.hidden", listed: false, windows: [open]), "it is open already")
        #expect(PcModeLaunch.canOpen("com.chat", listed: nil, windows: []), "the phone did not say")
        #expect(!PcModeLaunch.canOpen("android", listed: nil, windows: []))
        #expect(!PcModeLaunch.canOpen("com.conduit.companion", listed: true, windows: []))
    }
}

@Suite struct DesktopIconsTests {
    private func words(_ request: DesktopIconsRequest) throws -> [String] {
        let all = try PhoneShellCommand.desktopIcons(request)
        let start = ["cmd", "activity", "broadcast", "-a", "com.conduit.companion.action.DESKTOP_ICONS", "-p", "com.conduit.companion", "--es", "do"]
        #expect(Array(all.prefix(start.count)) == start)
        return Array(all.dropFirst(start.count))
    }

    /// What the phone reads: `DesktopIconsRequest.parse` in the companion.
    @Test func requestsArePlainWords() throws {
        #expect(try words(.show(display: 9)) == ["show", "--ei", "display", "9"])
        #expect(try words(.hide) == ["hide"])
        #expect(try words(.replace(["a.b", "c.d"])) == ["replace", "--es", "packages", "a.b,c.d"])
        #expect(try words(.add("a.b")) == ["add", "--es", "packages", "a.b"])
        #expect(try words(.remove("a.b")) == ["remove", "--es", "packages", "a.b"])
        let at = try #require(PixelRect(left: -5, top: 0, right: 100, bottom: 200))
        #expect(try words(.windows([DesktopIconWindow(package: "a.b", bounds: at), DesktopIconWindow(package: "c.d", bounds: at)]))
            == ["windows", "--es", "windows", "a.b:-5:0:100:200,c.d:-5:0:100:200"])
        #expect(try words(.windows([])) == ["windows", "--es", "windows", "none"], "the shell drops empty words")
    }

    @Test func nothingElseReachesTheShell() {
        for bad in ["a", "a.b;reboot", "$(x).y", "a.b c.d", ""] {
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.desktopIcons(.add(bad)) }
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.desktopIcons(.replace(["a.b", bad])) }
        }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.desktopIcons(.show(display: -1)) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.desktopIcons(.replace([])) }
    }

    @Test func theAnswerIsReadFromAm() {
        let intro = "Broadcasting: Intent { act=com.conduit.companion.action.DESKTOP_ICONS flg=0x400000 pkg=com.conduit.companion (has extras) }\n"
        #expect(DesktopIconsAnswer.parse(intro + "Broadcast completed: result=0, data=\"icons:a.b,c.d\"\n") == .packages(["a.b", "c.d"]))
        #expect(DesktopIconsAnswer.parse(intro + "Broadcast completed: result=0, data=\"icons:\"\n") == .packages([]))
        #expect(DesktopIconsAnswer.parse(intro + "Broadcast completed: result=0, data=\"icons:?\"\n") == .unset)
        #expect(DesktopIconsAnswer.parse(intro + "Broadcast completed: result=0\n") == nil, "an older phone app")
        #expect(DesktopIconsAnswer.parse("data=\"icons:a.b") == nil)
    }

    /// The same case as in the Linux app (`a_new_desktop_has_everyday_apps`).
    @Test func aNewDesktopHasEverydayApps() {
        let apps: [(package: String, category: AppCategory)] = [
            ("x.browser", .internet), ("x.zz", .other), ("x.chess", .games), ("x.browser2", .internet),
        ]
        #expect(FirstDesktopIcons.pick(pinned: ["x.zz", "gone.app"], apps: apps) == ["x.zz", "x.browser", "x.chess"])
        let many = (0..<20).map { (package: "a.b\($0)", category: AppCategory.internet) }
        #expect(FirstDesktopIcons.pick(pinned: many.map(\.package), apps: many).count == FirstDesktopIcons.count)
    }
}
