import Testing
@testable import ConduitHelpers

@Suite struct CommandSearchTests {
    private func commands(_ change: (inout CommandSituation) -> Void = { _ in }) -> [SearchCommand] {
        var now = CommandSituation()
        change(&now)
        return CommandSearch.commands(now, canPerform: { $0 != .toggleMirror || now.isConnected },
                                      keys: { ShortcutDefaults.combo(for: $0)?.displayString })
    }

    private func titles(_ query: String, _ list: [SearchCommand]) -> [String] {
        CommandSearch.results(query, in: list).map(\.title)
    }

    @Test func pagesComeFirstAndSingleSettingsWaitForAQuery() {
        let all = CommandSearch.results("", in: commands())
        #expect(all.prefix(6).map(\.title) == ["Home", "Files", "Apps", "Alerts", "Mirror", "Activity"])
        #expect(all.first?.keys == "⌘1")
        #expect(!all.contains { if case .settings = $0.act { return true } else { return false } })
        #expect(CommandSearch.results("   ", in: commands()) == all)
    }

    @Test func idsAreUnique() {
        let list = commands { $0.otherPhones = [.init(peerId: "a", name: "One"), .init(peerId: "b", name: "One")] }
        #expect(Set(list.map(\.id)).count == list.count)
    }

    @Test func everyAppActionIsReachable() {
        // Opening the search from itself and focusing another field make no sense here.
        let left: Set<ShortcutAction> = [.openCommands, .focusSearch, .toggleWorkspace]
        let listed = commands().compactMap { c -> ShortcutAction? in if case .shortcut(let a) = c.act { return a } else { return nil } }
        let wanted = (ShortcutAction.actions(in: .appNavigation) + ShortcutAction.actions(in: .appActions)).filter { !left.contains($0) }
        #expect(Set(listed) == Set(wanted) && listed.count == wanted.count)
    }

    @Test func theBestTitleWins() {
        #expect(titles("mirror", commands()).first == "Mirror")
        #expect(titles("sett", commands()).first == "Settings")
        #expect(titles("set up", commands()).first == "Set up your phone")
        #expect(titles("glass", commands()) == ["Wallpaper and style"])
        #expect(titles("add phone", commands()).first == "Pair a phone")
        #expect(titles("⌘M", commands()) == ["Phone screen"])
        #expect(titles("QUICK wifi", commands()).isEmpty, "every word must be found")
        #expect(titles("Wi-Fi", commands()).contains("Phone's Wi-Fi on or off"))
        #expect(titles("nothing like this", commands()).isEmpty)
    }

    @Test func aTypedNumberIsThereToBeCalled() throws {
        let on = commands { $0.isConnected = true }
        let found = CommandSearch.results(" +49 30 1234567 ", in: on)
        let number = try #require(PhoneNumber("+49 30 1234567"))
        #expect(found.map(\.act) == [.call(number)] && found[0].title == "Call +49 30 1234567" && found[0].isEnabled)
        #expect(CommandSearch.results("0301234567", in: commands()).map(\.isEnabled) == [false], "no phone")
        #expect(titles("5555", on) == ["Screen over Wi-Fi", "Call 5555"])
        #expect(titles("dial", on).first == "Call a number")
        #expect(!titles("31.12.2026", on).contains { $0.hasPrefix("Call 31") })
    }

    /// What things were called before, and what people say who never read a manual.
    @Test func otherWordsFindTheSameThings() {
        let words = [
            "mirror": "Phone screen", "scrcpy": "Phone screen", "mount": "Show in Finder", "eject": "Show in Finder", "apk": "Apps",
            "handoff": "Alerts, clipboard and files", "density": "PC Mode settings", "monocle": "PC Mode settings", "disarm": "Screen over Wi-Fi",
            "push": "Send to phone", "pull": "Recent clips", "mirror & camera": "Mirror",
            "photos": "Files", "music": "Home", "dark mode": "Wallpaper and style", "find my phone": "Ring phone", "sms": "Alerts",
            "text message": "Alerts", "volume": "Home", "preferences": "Alerts, clipboard and files", "samsung dex": "PC Mode", "desktop": "PC Mode",
            "webcam": "Phone camera", "help": "Keyboard shortcuts",
        ]
        for (word, title) in words { #expect(titles(word, commands()).contains(title), "\(word)") }
    }

    @Test func titlesFollowTheState() {
        let off = titles("", commands()), on = titles("", commands {
            $0.isConnected = true
            $0.isMirroring = true
            $0.isRinging = true
            $0.isMounted = true
            $0.isClipboardSyncOn = true
            $0.otherPhones = [.init(peerId: "x", name: "Old phone")]
        })
        #expect(off.contains("Phone screen") && on.contains("Close phone screen"))
        #expect(off.contains("Ring phone") && on.contains("Stop ringing"))
        #expect(off.contains("Connect") && on.contains("Disconnect"))
        #expect(off.contains("Show in Finder") && on.contains("Hide from Finder"))
        #expect(on.contains("Turn the shared clipboard off") && on.contains("Switch to Old phone"))
    }

    @Test func whatCannotBeDoneIsListedButOff() {
        let mirror = commands().first { $0.act == .shortcut(.toggleMirror) }
        #expect(mirror?.isEnabled == false)
        #expect(commands { $0.isConnected = true }.first { $0.act == .shortcut(.toggleMirror) }?.isEnabled == true)
        #expect(commands().first { $0.act == .ring }?.isEnabled == false)
        #expect(commands().first { $0.act == .connect }?.isEnabled == false)
        #expect(commands { $0.hasPairedPhone = true }.first { $0.act == .connect }?.isEnabled == true)
    }

    @Test func whatIsOffSaysWhy() {
        let list = commands()
        func why(_ act: SearchCommand.Act, _ connected: Bool = false) -> String? {
            list.first { $0.act == act }.map { CommandSearch.reason($0, isConnected: connected) }
        }
        #expect(why(.connect) == "Pair a phone first" && why(.pairQr) == "Pairing is already open")
        #expect(why(.ring) == "Connect the phone first" && why(.shortcut(.togglePcMode), true) == "Not possible right now")
    }

    @Test func arrowsStopAtTheEnds() {
        #expect(CommandSearch.moved(0, by: -1, count: 4) == 0)
        #expect(CommandSearch.moved(0, by: 1, count: 4) == 1)
        #expect(CommandSearch.moved(3, by: 1, count: 4) == 3)
        #expect(CommandSearch.moved(5, by: -1, count: 0) == 0)
    }
}
