import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct WhatsNewTests {
    /// The file both apps ship.
    private func shipped() throws -> Data {
        let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent()
        return try Data(contentsOf: repo.appendingPathComponent("linux/conduit-gtk/data/whatsnew.json"))
    }

    @Test func theShippedNotesAreComplete() throws {
        let json = try shipped()
        let notes = try #require(WhatsNew(json: json))
        #expect(notes.items.count >= 5)
        #expect(Set(notes.items.map(\.title)).count == notes.items.count)
        for item in notes.items {
            #expect(!item.icon.isEmpty && !item.title.isEmpty && item.text.hasSuffix("."))
            // No placeholder left, and nothing that is only true on Linux.
            #expect(!(item.title + item.text).contains("{") && !(item.title + item.text).contains("webcam"))
            #expect(item.text.count <= 160, "\(item.title)")
        }
        #expect(notes.items.contains { $0.text.contains("⌘K") })
    }

    @Test func itShowsOnceAfterAnUpdate() {
        #expect(WhatsNew.decide(current: "2026.12.27", seen: nil, isNewInstall: false) == .show)
        #expect(WhatsNew.decide(current: "2026.12.27", seen: "2026.12.27", isNewInstall: false) == .nothing)
        #expect(WhatsNew.decide(current: "2027.01.09", seen: "2026.12.27", isNewInstall: false) == .show)
    }

    @Test func aNewInstallHasNothingNew() {
        #expect(WhatsNew.decide(current: "2026.12.27", seen: nil, isNewInstall: true) == .remember)
        // Its first update has.
        #expect(WhatsNew.decide(current: "2027.01.09", seen: "2026.12.27", isNewInstall: true) == .show)
    }

    @Test func anOlderAppOrADamagedValueIsHarmless() {
        #expect(WhatsNew.decide(current: "2026.12.27", seen: "2027.01.09", isNewInstall: false) == .nothing)
        #expect(WhatsNew.decide(current: "2026.12.27", seen: "zzz", isNewInstall: false) == .show)
        #expect(WhatsNew(json: Data("{}".utf8)) == nil)
        #expect(WhatsNew(json: Data(#"{"id":"soon","items":[]}"#.utf8)) == nil)
    }

    @Test func onlyWhatIsTrueHereIsListed() throws {
        let json = #"{"id":"2026.01.02","items":[{"icon":"a","title":"On {computer}","text":"Press {search}."},{"icon":"b","title":"L","text":"t.","only":"linux"},{"icon":"c","title":"M","text":"t.","only":"mac"}]}"#
        let notes = try #require(WhatsNew(json: Data(json.utf8)))
        #expect(notes.items.map(\.title) == ["On this Mac", "M"])
        #expect(notes.items.first?.text == "Press ⌘K.")
    }
}
