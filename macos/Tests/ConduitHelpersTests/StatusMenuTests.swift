import Testing
@testable import ConduitHelpers

@Suite struct StatusMenuTests {
    @Test func whatIsUsedOftenStandsInTheMenuAndTheRestUnderOptions() {
        #expect(StatusMenu.main.map { $0.map { $0.title() }.filter { !$0.isEmpty } } == [
            ["macOS blocks the way to your phone (Local Network)", "Wireless is off on the phone: cable only", "Connect", "Open Conduit",
             "Switch phone"],
            ["Phone screen", "Continue here", "PC Mode", "Phone camera", "Send to phone…", "Ring phone"],
            ["Options", "Settings…"],
            ["Quit Conduit"],
        ])
        #expect(StatusMenu.submenu.first?.map { $0.title() }
            == ["Shared clipboard", "Photos and screenshots", "Copy photos and screenshots by itself", "Floating alerts", "Hide sensitive apps"])
    }

    @Test func everythingIsThereOnce() {
        let all = (StatusMenu.main + StatusMenu.submenu).flatMap { $0 }
        #expect(all.count == StatusMenu.allCases.count && Set(all) == Set(StatusMenu.allCases))
    }

    @Test func whatRunsSaysHowToEndIt() {
        for item in [StatusMenu.screen, .pcMode, .camera, .ring, .finder, .screenOverWifi] {
            #expect(item.title(isOn: true) != item.title(), "\(item)")
        }
        // The same words as in Settings and on the wireless screen's own button.
        #expect(StatusMenu.screenOverWifi.title() == WirelessScrcpyStatus().menuTitle)
        // The switches are called what Settings calls them.
        for item in StatusMenu.submenu[0] { #expect(SettingsSearch.entries.contains { $0.title == item.title() }, "\(item)") }
    }
}
