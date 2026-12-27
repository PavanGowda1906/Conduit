import Foundation
import Testing

/// An icon without a glyph in `PixelIcon.codepoints` shows as a stand-in circle, which nobody notices in code.
@Suite struct PixelIconNamesTests {
    @Test func everyIconNamedInTheAppHasItsGlyph() throws {
        let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Conduit")
        let table = try String(contentsOf: app.appendingPathComponent("UI/PixelTheme/PixelIcon.swift"), encoding: .utf8)
        let known = Set(table.matches(of: /"([a-z0-9_]+)": "\\u\{/).map { String($0.1) })
        #expect(known.count > 100)
        let files = try #require(FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil))
        var missing: [String: String] = [:]
        for case let file as URL in files where file.pathExtension == "swift" {
            let source = try String(contentsOf: file, encoding: .utf8)
            for use in source.matches(of: /(?:PixelIcon\(|circularBadge\(|icon: )"([a-z0-9_]+)"/) where !known.contains(String(use.1)) {
                missing[String(use.1)] = file.lastPathComponent
            }
        }
        #expect(missing == [:])
    }
}
