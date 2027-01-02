import ConduitHelpers
import Foundation

/// Applies the global settings a PC Mode session needs (`FreeformSettingsPlan.targets`: freeform
/// windows on, forced desktop decorations off) and puts the phone's own values back afterwards.
///
/// Before the first write, the original values are journaled per phone (`RecoveryJournalFile`)
/// (`ro.serialno`). The journal is replayed when PC Mode stops, after an unexpected exit, at quit,
/// and on the next launch after a crash. Settings that already have the needed value are never
/// written and never journaled. Quick Settings' Screen Off is journaled the same way
/// (`displayPoweredOff`), so the phone's display always comes back on, and so is adaptive
/// brightness, which a brightness set from here turns off.
actor FreeformSettingsGuard {
    enum GuardError: Error, LocalizedError {
        case unexpectedValue
        case notApplied
        case unknownPhone

        var errorDescription: String? {
            switch self {
            case .unexpectedValue: return "The phone reported an unexpected window setting; PC Mode left it alone"
            case .notApplied: return "The phone did not apply the PC Mode window settings"
            case .unknownPhone: return "Could not identify the phone"
            }
        }
    }

    /// One instance, so every journal update (PC Mode settings, Screen Off from either path)
    /// runs on the same actor (R-33).
    static let shared = FreeformSettingsGuard()

    /// R-46: recovery state in its own atomically written file, not in UserDefaults.
    nonisolated static let journalFile: RecoveryJournalFile? = {
        guard let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
        else { return nil }
        let file = RecoveryJournalFile.pcModeJournal(appSupport: appSupport)
        file.adoptLegacy(from: .standard, key: .pcModeLegacySettingsJournal)
        return file
    }()

    /// A journal from an earlier session is waiting to be replayed.
    nonisolated static var hasPendingRestore: Bool {
        !loadJournals().isEmpty
    }

    func prepare(serial: String) async throws {
        let serialNo = try await phoneSerialNo(serial: serial)
        var changes: [(PhoneShellCommand.GlobalSetting, Int)] = []
        var originals: [PhoneShellCommand.GlobalSetting: SettingValue] = [:]
        for (setting, target) in FreeformSettingsPlan.targets {
            let current = try await read(setting, serial: serial)
            guard FreeformSettingsPlan.needsChange(current, target: target) else { continue }
            changes.append((setting, target))
            originals[setting] = current
        }
        guard !changes.isEmpty else { return }
        // Written before the first change, so a crash right after a write can still be undone.
        Self.saveJournals(FreeformSettingsPlan.adding(
            FreeformSettingsJournal(phoneSerialNo: serialNo, originals: originals), to: Self.loadJournals()))
        for (setting, target) in changes {
            guard try await write(setting, .int(target), serial: serial) else { throw GuardError.notApplied }
        }
    }

    /// Puts back the journaled values for the phone on `serial`, powering its display back on first
    /// when Screen Off left it off. The outcome is the caller's to publish (R-31): never assume a
    /// settings write worked.
    @discardableResult
    func restore(serial: String) async -> SettingsRestoreOutcome {
        guard let serialNo = try? await phoneSerialNo(serial: serial) else { return .unreachable }
        guard let journal = Self.loadJournals().first(where: { $0.phoneSerialNo == serialNo }) else { return .clean }
        var displayOff = false
        if journal.displayPoweredOff {
            do {
                try await powerOnDisplay(serial: serial)
                Self.updateJournals { FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serialNo, in: $0) }
            } catch let error as PhoneShellError where error.isUnknownCommand {
                // A phone without the command never went dark by it (Android 11).
                Self.updateJournals { FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serialNo, in: $0) }
            } catch {
                // The flag stays, so the next restore tries again; the settings are still put back.
                displayOff = true
            }
        }
        var left = journal.originals.count
        if journal.adaptiveBrightnessOff {
            do {
                _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.adaptiveBrightnessOn, timeout: 4)
                Self.updateJournals { FreeformSettingsPlan.clearingAdaptiveBrightnessOff(phoneSerialNo: serialNo, in: $0) }
            } catch {
                left += 1
            }
        }
        guard !journal.originals.isEmpty else {
            return .make(phoneReached: true, displayStillOff: displayOff, settingsLeft: left)
        }
        do {
            for (setting, original) in journal.originals {
                guard try await write(setting, original, serial: serial) else {
                    return .make(phoneReached: true, displayStillOff: displayOff, settingsLeft: left)
                }
                left -= 1
            }
        } catch {
            return .make(phoneReached: true, displayStillOff: displayOff, settingsLeft: left)
        }
        Self.updateJournals { FreeformSettingsPlan.removingOriginals(phoneSerialNo: serialNo, in: $0) }
        return .make(phoneReached: true, displayStillOff: displayOff, settingsLeft: left)
    }

    // MARK: Adaptive brightness

    /// Call it before the first brightness set by hand: adaptive brightness is journaled when it is on.
    func noteAdaptiveBrightness(serial: String) async throws {
        let mode = try await PhoneShell.run(serial: serial, PhoneShellCommand.adaptiveBrightnessGet, timeout: 3)
        guard mode.trimmingCharacters(in: .whitespacesAndNewlines) == "1" else { return }
        try await markAdaptiveBrightnessOff(serial: serial)
    }

    func markAdaptiveBrightnessOff(serial: String) async throws {
        let serialNo = try await phoneSerialNo(serial: serial)
        Self.updateJournals { FreeformSettingsPlan.markingAdaptiveBrightnessOff(phoneSerialNo: serialNo, in: $0) }
    }

    // MARK: Screen Off

    /// Journals that the phone's display is about to be powered off. Call it before sending
    /// `cmd display power-off 0`, so a crash right after still gets the display back on.
    func markDisplayPoweredOff(serial: String) async throws {
        let serialNo = try await phoneSerialNo(serial: serial)
        Self.updateJournals { FreeformSettingsPlan.markingDisplayPoweredOff(phoneSerialNo: serialNo, in: $0) }
    }

    /// The display is on again; forgets the flag (and the journal when nothing else is pending).
    func clearDisplayPoweredOff(serial: String) async throws {
        let serialNo = try await phoneSerialNo(serial: serial)
        Self.updateJournals { FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serialNo, in: $0) }
    }

    /// `cmd display power-reset 0`; phones before Android 16 only know `power-on 0` (G9).
    func powerOnDisplay(serial: String) async throws {
        do {
            try await PhoneScreenPower.run(serial: serial, PhoneShellCommand.displayPowerReset,
                                           timeout: PhoneShellCommand.displayPowerTimeout)
        } catch let error as PhoneShellError where error.isUnknownCommand {
            try await PhoneScreenPower.run(serial: serial, PhoneShellCommand.displayPowerOnLegacy,
                                           timeout: PhoneShellCommand.displayPowerTimeout)
        }
    }

    /// App termination: best effort within about five seconds, blocking the calling thread.
    nonisolated static func restoreBlocking(serial: String) {
        guard let adb = TunnelModel.locateADB() else { return }
        guard !loadJournals().isEmpty else { return }
        let base = ["-s", serial, "shell"]
        guard let id = AdbRunner.runBlocking(adbPath: adb, arguments: base + PhoneShellCommand.serialNumber, timeout: 1),
              id.succeeded else { return }
        let serialNo = id.output.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let journal = loadJournals().first(where: { $0.phoneSerialNo == serialNo }) else { return }
        if journal.displayPoweredOff {
            let send = { (command: [String]) -> (ok: Bool, unknown: Bool) in
                guard let r = AdbRunner.runBlocking(adbPath: adb, arguments: base + command, timeout: 8) else { return (false, false) }
                let refusal = PhoneShellOutput.refusal(in: r.output)
                return (r.succeeded && refusal == nil, refusal.map(PhoneShellOutput.isUnknown) == true)
            }
            var lit = send(PhoneShellCommand.displayPowerReset)
            if lit.unknown { lit = send(PhoneShellCommand.displayPowerOnLegacy) }
            // Neither is known: the phone never went dark by command either.
            if lit.ok || lit.unknown {
                updateJournals { FreeformSettingsPlan.clearingDisplayPoweredOff(phoneSerialNo: serialNo, in: $0) }
            }
        }
        if journal.adaptiveBrightnessOff,
           let r = AdbRunner.runBlocking(adbPath: adb, arguments: base + PhoneShellCommand.adaptiveBrightnessOn, timeout: 2),
           r.succeeded, PhoneShellOutput.refusal(in: r.output) == nil {
            updateJournals { FreeformSettingsPlan.clearingAdaptiveBrightnessOff(phoneSerialNo: serialNo, in: $0) }
        }
        guard !journal.originals.isEmpty else { return }
        let readBack = { (setting: PhoneShellCommand.GlobalSetting) -> SettingValue? in
            guard let check = AdbRunner.runBlocking(adbPath: adb, arguments: base + PhoneShellCommand.getGlobal(setting), timeout: 1)
            else { return nil }
            return SettingValue.parse(check.output)
        }
        for (setting, original) in journal.originals {
            guard let commands = try? writeCommands(setting, original) else { return }
            var applied = false
            for command in commands where !applied {
                guard let r = AdbRunner.runBlocking(adbPath: adb, arguments: base + command, timeout: 1), r.succeeded else { continue }
                applied = readBack(setting) == original
            }
            guard applied else { return }
        }
        updateJournals { FreeformSettingsPlan.removingOriginals(phoneSerialNo: serialNo, in: $0) }
    }

    // MARK: Helpers

    /// The ways to store `value`, tried in order until a read-back matches: `settings put`, then the
    /// settings content provider for phones that ignore shell `put` (OriginOS 7).
    nonisolated private static func writeCommands(_ setting: PhoneShellCommand.GlobalSetting, _ value: SettingValue) throws -> [[String]] {
        switch value {
        case .unset: return [PhoneShellCommand.deleteGlobal(setting)]
        case .int(let v): return [try PhoneShellCommand.putGlobal(setting, v), try PhoneShellCommand.insertGlobal(setting, v)]
        }
    }

    /// Writes `value` and confirms it by reading it back; `false` when no write path stuck.
    private func write(_ setting: PhoneShellCommand.GlobalSetting, _ value: SettingValue, serial: String) async throws -> Bool {
        for command in try Self.writeCommands(setting, value) {
            _ = try await PhoneShell.run(serial: serial, command)
            if try await read(setting, serial: serial) == value { return true }
        }
        return false
    }

    private func read(_ setting: PhoneShellCommand.GlobalSetting, serial: String) async throws -> SettingValue {
        let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.getGlobal(setting))
        guard let value = SettingValue.parse(out) else { throw GuardError.unexpectedValue }
        return value
    }

    private func phoneSerialNo(serial: String) async throws -> String {
        let out = try await PhoneShell.run(serial: serial, PhoneShellCommand.serialNumber)
        let value = out.trimmingCharacters(in: .whitespacesAndNewlines)
        guard FreeformSettingsPlan.isValidSerialNo(value) else { throw GuardError.unknownPhone }
        return value
    }

    nonisolated private static func loadJournals() -> [FreeformSettingsJournal] {
        FreeformSettingsPlan.decodeJournals(journalFile?.read())
    }

    /// Load, change and save with no suspension in between, so a write made while another call
    /// was waiting on the phone is never overwritten with a stale list.
    nonisolated private static func updateJournals(_ change: ([FreeformSettingsJournal]) -> [FreeformSettingsJournal]) {
        saveJournals(change(loadJournals()))
    }

    /// A journal that cannot be encoded or written keeps the previous file, so recovery never
    /// loses what it already knew (R-46: no silent `try?` drop of the whole journal).
    nonisolated private static func saveJournals(_ list: [FreeformSettingsJournal]) {
        guard let file = journalFile else { return }
        if list.isEmpty {
            try? file.write(nil)
        } else if let data = FreeformSettingsPlan.encodeJournals(list) {
            try? file.write(data)
        }
    }
}
