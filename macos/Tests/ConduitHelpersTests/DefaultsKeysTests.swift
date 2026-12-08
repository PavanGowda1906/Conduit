import Foundation
import Testing
@testable import ConduitHelpers

/// R-46: one key registry; the PC Mode journal moved to an atomically written file.
@Suite struct DefaultsKeysTests {
    @MainActor @Test func everyKeyIsUniqueAndKeepsItsStoredName() {
        let raw = DefaultsKey.allCases.map(\.rawValue)
        #expect(Set(raw).count == raw.count)
        // The strings already on disk: renaming any of these would lose a user's setting.
        #expect(DefaultsKey.clipboardAutoSync.rawValue == "clipboardAutoSync")
        #expect(DefaultsKey.pcModeOptions.rawValue == "conduit.pcMode.options")
        #expect(DefaultsKey.lastLanHost.rawValue == LastLanHostStore.hostKey)
        #expect(DefaultsKey.shortcuts.rawValue == ShortcutStore.defaultsKey)
        #expect(DefaultsKey.cameraRecording.rawValue == CameraRecordingStore.defaultsKey)
        #expect(DefaultsKey.pcModePinnedPackages.rawValue == PinnedApps.defaultsKey)
    }

    @Test func journalFileRoundTripsAndAdoptsTheLegacyCopyOnce() throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-journal-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: base) }
        let file = RecoveryJournalFile.pcModeJournal(appSupport: base)
        #expect(file.read() == nil)
        try file.write(Data([1, 2, 3]))
        #expect(file.read() == Data([1, 2, 3]))
        let mode = try FileManager.default.attributesOfItem(atPath: file.url.path)[.posixPermissions] as? NSNumber
        #expect(mode?.intValue == 0o600)
        try file.write(nil)
        #expect(file.read() == nil)

        let suite = "conduit.test.journal.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(Data([9]), forKey: DefaultsKey.pcModeLegacySettingsJournal.rawValue)
        file.adoptLegacy(from: defaults, key: .pcModeLegacySettingsJournal)
        #expect(file.read() == Data([9]))
        #expect(defaults.data(forKey: DefaultsKey.pcModeLegacySettingsJournal.rawValue) == nil)
    }
}
