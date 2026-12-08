import Foundation
import Testing
@testable import ConduitHelpers

/// F-59: unpair removes the icon cache of every device and nothing else.
@Suite struct AppIconCacheTests {
    @Test func removeAllDeletesOnlyTheIconCache() throws {
        let base = FileManager.default.temporaryDirectory
            .appendingPathComponent("conduit-icons-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: base) }
        let icons = AppIconCache.root(appSupport: base).appendingPathComponent("Pixel", isDirectory: true)
        try FileManager.default.createDirectory(at: icons, withIntermediateDirectories: true)
        try Data([1]).write(to: icons.appendingPathComponent("a.b.png"))
        let sibling = base.appendingPathComponent("Conduit/keep.txt")
        try Data([2]).write(to: sibling)
        AppIconCache.removeAll(appSupport: base)
        #expect(!FileManager.default.fileExists(atPath: AppIconCache.root(appSupport: base).path))
        #expect(FileManager.default.fileExists(atPath: sibling.path))
        AppIconCache.removeAll(appSupport: base) // idempotent
    }
}
