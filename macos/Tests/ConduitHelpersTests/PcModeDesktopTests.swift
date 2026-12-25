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
        let listed: Set = ["com.chat", "com.conduit.companion"]
        let open = PhoneTask(taskId: 4, rootTaskId: 4, displayId: 9, component: "com.hidden/.Main",
                             bounds: try #require(PixelRect(left: 0, top: 0, right: 10, bottom: 10)), isVisible: true, zOrder: 0)
        #expect(PcModeLaunch.canOpen("com.chat", listed: listed, windows: []))
        #expect(!PcModeLaunch.canOpen("com.android.providers.downloads.ui", listed: listed, windows: []))
        #expect(PcModeLaunch.canOpen("com.hidden", listed: listed, windows: [open]), "it is open already")
        #expect(PcModeLaunch.canOpen("com.chat", listed: nil, windows: []), "the list is not here yet")
        #expect(!PcModeLaunch.canOpen("android", listed: nil, windows: []))
        #expect(!PcModeLaunch.canOpen("com.conduit.companion", listed: listed, windows: []))
    }
}
