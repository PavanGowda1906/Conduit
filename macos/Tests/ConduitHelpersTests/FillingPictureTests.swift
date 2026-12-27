import Foundation
import Testing

/// Home's top row did not answer the mouse while music played: the cut-off part of the artwork lay over it.
@Test func onlyFillingPictureFillsACard() throws {
    let app = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().appendingPathComponent("Conduit")
    let files = try #require(FileManager.default.enumerator(at: app, includingPropertiesForKeys: nil))
    var users: [String] = []
    for case let file as URL in files where file.pathExtension == "swift" {
        let code = try String(contentsOf: file, encoding: .utf8)
        if code.contains("contentMode: .fill)") || code.contains("scaledToFill()") { users.append(file.lastPathComponent) }
    }
    #expect(users == ["FillingPicture.swift"])
    let picture = try String(contentsOf: app.appendingPathComponent("UI/PixelTheme/FillingPicture.swift"), encoding: .utf8)
    #expect(picture.contains(".allowsHitTesting(false)"))
}
