import Foundation
import Testing
@testable import ConduitHelpers

/// Port of the Linux app's tests in `ui/settings.rs`, with the Mac's rows.
@Suite struct SettingsSearchTests {
    private func titles(_ query: String) -> [String] { SettingsSearch.results(query).map(\.title) }

    @Test func searchFindsSettingsByWhatPeopleCallThem() {
        #expect(titles("") == [] && titles("  ") == [])
        #expect(titles("fps") == ["Show frame rate"])
        #expect(titles("Frame  rate") == ["Show frame rate"])
        #expect(titles("wi-fi").contains("Screen over Wi-Fi") && titles("wifi").contains("Connection mode"))
        // Every word has to match, in any field.
        #expect(titles("mirror joystick") == ["Game controllers"])
        #expect(titles("zzz").isEmpty)
        // A title that starts with the words comes first.
        #expect(titles("scrcpy").first == "scrcpy")
        #expect(titles("screen").first == "Screen over Wi-Fi")
        #expect(titles("nearby") == ["Switch by itself"])
    }

    /// What these settings were called before.
    @Test(arguments: [("wireless scrcpy", "Screen over Wi-Fi"), ("auto-disarm", "Turn off when unused"), ("handoff", "Photos and screenshots"),
                      ("auto-sync", "Shared clipboard"), ("true mouse", "Mouse drag selects text in PC Mode"),
                      ("mouse instead of touch", "Mouse drag selects text"), ("stream numbers", "Show frame rate"),
                      ("move apps", "Keep apps open on the phone when PC Mode ends"), ("call awareness", "Call alerts"),
                      ("wallpaper", "Wallpaper and style"), ("dark mode", "Wallpaper and style"), ("peer", "Details"),
                      ("dex", "Right-click in PC Mode"), ("login", "Open at login")])
    func oldNamesStillFindThem(_ old: String, _ title: String) {
        #expect(titles(old).contains(title), "\(old)")
    }

    @Test func idsAreUnambiguous() {
        #expect(Set(SettingsSearch.entries.map(\.id)).count == SettingsSearch.entries.count)
        for group in SettingsGroup.allCases {
            #expect(SettingsSearch.entries.contains { $0.group == group }, "\(group)")
        }
    }

    private func source() throws -> String {
        let ui = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("Conduit/UI")
        let files = try #require(FileManager.default.enumerator(at: ui, includingPropertiesForKeys: nil)).compactMap { $0 as? URL }
        return try files.filter { $0.pathExtension == "swift" }.map { try String(contentsOf: $0, encoding: .utf8) }.joined()
    }

    /// The search jumps to a row by its title: each one is still written like that somewhere in the window.
    @Test func everyTitleIsStillInTheWindow() throws {
        let source = try source()
        // Rows that take their title from here.
        let shared = PhoneSetup.Grant.allCases.map(\.rawValue) + [BrokenScreen.title, StaysAllowed.title, CallHandover.title]
        for e in SettingsSearch.entries where !shared.contains(e.title) { #expect(source.contains("\"\(e.title)\""), "\(e.title)") }
    }

    /// The command search and "How to fix" land on a part of the page, and open what is closed there.
    @Test func everyPartHasItsPlace() throws {
        #expect(SettingsGroup.allCases.map(\.title) == ["Phone", "Alerts and calls", "Clipboard and files", "Mirror and PC Mode", "Look",
                                                        "Shortcuts", "This Mac", "About"])
        let source = try source()
        for part in SettingsPart.allCases { #expect(source.contains(".id(SettingsPart.\(part.rawValue))"), "\(part)") }
        #expect(SettingsPart.permissions.group == .phone && SettingsPart.permissions.fold == .allowed)
        #expect(SettingsPart.shortcuts.group == .shortcuts && SettingsPart.shortcuts.fold == .shortcuts)
        #expect(SettingsPart.allCases.filter { $0.fold != nil } == [.permissions, .shortcuts])
        for fold in SettingsFold.allCases { #expect(SettingsSearch.entries.contains { $0.fold == fold }, "\(fold)") }
    }

    @Test func theListMarksTheGroupAtTheTop() {
        #expect(SettingsGroup.current(tops: [:]) == .phone)
        #expect(SettingsGroup.current(tops: [.phone: 0, .alerts: 900, .files: 1300]) == .phone)
        #expect(SettingsGroup.current(tops: [.phone: -870, .alerts: 30, .files: 430]) == .alerts)
        #expect(SettingsGroup.current(tops: [.phone: -4000, .alerts: -3000, .about: 500, .thisMac: -20]) == .thisMac)
        #expect(SettingsGroup.current(tops: [.phone: -4000, .alerts: -3000, .about: 500, .thisMac: -20], isAtEnd: true) == .about)
    }
}

@Suite struct PhonePermissionListTests {
    private func said(reads: Bool = true, arrive: Bool = true, shows: Bool = true, files: Bool = true) -> PhonePermission.Said {
        .init(readsAlerts: reads, alertsArrive: arrive, showsNotifications: shows, allFiles: files)
    }

    @Test func eachIsListedOnceAndWhatIsMissingComesFirst() {
        let list = PhonePermission.list(adb: [.notificationAccess: true, .allFilesAccess: true, .postNotifications: true, .camera: false],
                                        said: said(files: false), sdk: 36)
        #expect(list.map(\.grant) == [.allFilesAccess, .camera, .notificationAccess, .postNotifications])
        #expect(list.map(\.isAllowed) == [false, false, true, true], "what the phone app says counts more than what adb read")
        #expect(PhonePermission.list(adb: [:], said: nil, sdk: nil).isEmpty)
    }

    /// Without adb there is only what the phone app says, and the way on the phone itself.
    @Test func withoutAdbItSaysWhereToAllowIt() throws {
        let list = PhonePermission.list(adb: [:], said: said(reads: false, arrive: false), sdk: 34)
        #expect(list.map(\.grant) == [.notificationAccess, .allFilesAccess, .postNotifications])
        #expect(try #require(list.first).detail.contains("restricted setting"))
        let stuck = PhonePermission.list(adb: [:], said: said(arrive: false), sdk: 34)
        #expect(stuck.first?.isAllowed == false && stuck.first?.detail == PhoneSetup.listenerHint, "allowed, but no alert arrives")
    }

    /// The line never promises what no button does.
    @Test func theLineAndTheButtonGoTogether() {
        func line(_ list: [PhonePermission], reachable: Bool = true, missingOverAdb: Int = 0) -> (String, Bool) {
            let can = PhonePermission.canSetUp(list, reachable: reachable, missingOverAdb: missingOverAdb)
            return (PhonePermission.summary(list, reachable: reachable, canSetUp: can), can)
        }
        let grants: [PhoneSetup.Grant: Bool] = [.notificationAccess: true, .camera: true]
        let missing = PhonePermission.list(adb: [.notificationAccess: true, .camera: false], said: said(), sdk: 34)
        #expect(line(missing, missingOverAdb: 1) == ("Conduit can allow these for you, then checks each one.", true))
        #expect(!line(missing, reachable: false, missingOverAdb: 1).1)
        // Granted as Android sees it, but no alert arrives: nothing Conduit could allow.
        let stuck = PhonePermission.list(adb: grants, said: said(arrive: false), sdk: 34)
        #expect(line(stuck) == ("Allow these on the phone.", false))
        // The phone app says it works: an older answer over adb offers nothing.
        let fine = PhonePermission.list(adb: grants, said: said(), sdk: 34)
        #expect(!line(fine, missingOverAdb: 1).1 && line(fine).0.hasPrefix("Everything"))
        #expect(line([], reachable: false).0.hasPrefix("Connect the phone"))
    }

    @Test func anOlderAndroidHasOtherOnes() {
        #expect(PhonePermission.list(adb: [:], said: said(), sdk: 29).map(\.grant) == [.notificationAccess, .storage])
        #expect(PhonePermission.list(adb: [.storage: true], said: said(files: false), sdk: nil).map(\.grant) == [.storage, .notificationAccess])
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
