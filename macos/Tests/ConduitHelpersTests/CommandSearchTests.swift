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
        #expect(all.prefix(6).map(\.title) == ["Home", "Files", "Apps", "Alerts", "Mirror & Camera", "Activity"])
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
        #expect(titles("mirror", commands()).first == "Mirror & Camera")
        #expect(titles("sett", commands()).first == "Settings")
        #expect(titles("set up", commands()).first == "Set up the phone")
        #expect(titles("glass", commands()) == ["Wallpaper & Style"])
        #expect(titles("add phone", commands()).first == "Add a phone")
        #expect(titles("⌘M", commands()) == ["Mirror the phone's screen"])
        #expect(titles("QUICK wifi", commands()).isEmpty, "every word must be found")
        #expect(titles("Wi-Fi", commands()).contains("Toggle Phone Wi-Fi"))
        #expect(titles("nothing like this", commands()).isEmpty)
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
        #expect(off.contains("Mirror the phone's screen") && on.contains("Stop mirroring"))
        #expect(off.contains("Ring the phone") && on.contains("Stop ringing"))
        #expect(off.contains("Connect") && on.contains("Disconnect"))
        #expect(off.contains("Show the phone in Finder") && on.contains("Remove the phone from Finder"))
        #expect(on.contains("Turn clipboard sync off") && on.contains("Switch to Old phone"))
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
