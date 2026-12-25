import Foundation
import Testing
@testable import ConduitHelpers

/// Port of the Linux app's tests in `ui/settings.rs`, with the Mac's rows.
@Suite struct SettingsSearchTests {
    private func titles(_ query: String) -> [String] { SettingsSearch.results(query).map(\.title) }

    @Test func searchFindsSettingsByWhatPeopleCallThem() {
        #expect(titles("") == [] && titles("  ") == [])
        #expect(titles("fps") == ["Show Stream Numbers"])
        #expect(titles("Frame  rate") == ["Show Stream Numbers"])
        #expect(titles("wi-fi").contains("Wireless scrcpy") && titles("wifi").contains("Connection Mode"))
        // Every word has to match, in any field.
        #expect(titles("mirror joystick") == ["Game Controllers"])
        #expect(titles("zzz").isEmpty)
        // A title that starts with the words comes first.
        #expect(titles("scrcpy").first == "scrcpy")
        #expect(titles("screen").first == "Screenshot Handoff")
        #expect(titles("nearby") == ["Switch Automatically"])
    }

    @Test func idsAreUnambiguous() {
        #expect(Set(SettingsSearch.entries.map(\.id)).count == SettingsSearch.entries.count)
        for part in SettingsPart.allCases {
            #expect(SettingsSearch.entries.contains { $0.part == part }, "\(part)")
        }
    }

    /// The search jumps to a row by its title: each one is still written like that somewhere in the window.
    @Test func everyTitleIsStillInTheWindow() throws {
        let ui = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Conduit/UI")
        let files = try #require(FileManager.default.enumerator(at: ui, includingPropertiesForKeys: nil)).compactMap { $0 as? URL }
        let source = try files.filter { $0.pathExtension == "swift" }.map { try String(contentsOf: $0, encoding: .utf8) }.joined()
        for e in SettingsSearch.entries where e.title != e.part.title { #expect(source.contains("\"\(e.title)\""), "\(e.title)") }
    }
}

@Suite struct ToolPathTests {
    @Test func aPathIsCheckedWithoutRunningIt() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("tools-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let program = dir.appendingPathComponent("adb").path, text = dir.appendingPathComponent("notes").path
        FileManager.default.createFile(atPath: program, contents: Data(), attributes: [.posixPermissions: 0o755])
        FileManager.default.createFile(atPath: text, contents: Data(), attributes: [.posixPermissions: 0o644])
        #expect(ToolPath.check("  ") == .automatic)
        #expect(ToolPath.check(" \(program)\n") == .usable(program))
        #expect(ToolPath.check("~/adb", home: dir.path) == .usable(program))
        #expect(ToolPath.check("adb") == .refused("Type the whole path, starting with /"))
        #expect(ToolPath.check(dir.path + "/gone") == .refused("There is nothing at this path"))
        #expect(ToolPath.check(dir.path) == .refused("This is a folder. Add the program's name"))
        #expect(ToolPath.check(text) == .refused("This file is not a program"))

        let suite = "conduit.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        #expect(ToolPath.adb.find(["/nowhere/adb", program], in: defaults) == program)
        ToolPath.adb.store(text, in: defaults)
        #expect(ToolPath.adb.custom(in: defaults) == nil, "a path that can't be used is not kept")
        ToolPath.adb.store(program, in: defaults)
        #expect(ToolPath.adb.find(["/bin/ls"], in: defaults) == program)
        #expect(ToolPath.scrcpy.find(["/bin/ls"], in: defaults) == "/bin/ls")
        // The tool was removed: the usual places again, until it is back.
        try FileManager.default.removeItem(atPath: program)
        #expect(ToolPath.adb.find(["/bin/ls"], in: defaults) == "/bin/ls")
        ToolPath.adb.store("", in: defaults)
        #expect(defaults.string(forKey: DefaultsKey.toolAdbPath.rawValue) == nil)
    }
}

@Suite struct MacHealthTests {
    private func state(_ kind: MacHealth.Kind, _ f: MacHealth.Facts) -> MacHealth.Item? {
        MacHealth(f).items.first { $0.kind == kind }
    }

    @Test func onlyWhatIsNeededCountsAsMissing() {
        var f = MacHealth.Facts()
        #expect(MacHealth(f).items.map(\.kind) == MacHealth.Kind.allCases)
        #expect(MacHealth(f).missing.map(\.kind) == [.adb, .scrcpy])
        #expect(MacHealth(f).summary == "2 things need attention")
        (f.adbPath, f.scrcpyPath) = ("/x/adb", "/x/scrcpy")
        #expect(MacHealth(f).summary == "This Mac is ready")
        #expect(state(.adb, f)?.detail == "/x/adb")
        // Nobody asked for remote control: nothing to allow, no button.
        #expect(state(.accessibility, f)?.state == .notNeeded && state(.accessibility, f)?.fix == nil)
        f.remoteControlAllowed = true
        f.screenRecording = true
        #expect(MacHealth(f).summary == "Accessibility needs attention" && state(.accessibility, f)?.fix == "Allow…")
        #expect(state(.screenRecording, f)?.state == .ready)
    }

    @Test func whatMacosDoesNotSayIsNotCalledFine() {
        var f = MacHealth.Facts()
        #expect(state(.localNetwork, f)?.state == .unknown)
        f.localNetworkUsed = true
        #expect(state(.localNetwork, f)?.state == .ready)
        f.localNetworkRefused = true
        #expect(state(.localNetwork, f)?.state == .missing && state(.localNetwork, f)?.fix == "Open Settings")
        #expect(state(.openAtLogin, f)?.state == .notNeeded)
        f.loginNeedsApproval = true
        #expect(state(.openAtLogin, f)?.state == .missing)
        (f.loginNeedsApproval, f.opensAtLogin) = (false, true)
        #expect(state(.openAtLogin, f)?.state == .ready)
    }

    @Test func anUnknownFontIsTheBundledOne() {
        #expect(InterfaceFont(saved: nil) == .expressive && InterfaceFont(saved: "comic") == .expressive)
        #expect(InterfaceFont(saved: "system") == .system)
    }
}
