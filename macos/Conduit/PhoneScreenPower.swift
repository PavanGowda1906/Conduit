import ConduitHelpers
import Foundation

/// The single owner of "the phone's own screen is off" (R-33). The Mirror shortcut and PC Mode's
/// Quick Settings both read and write this one flag. A display powered off by command goes through
/// the restore journal (`FreeformSettingsGuard`); a panel darkened by the mirror is remembered by
/// `MirrorPanelController`. Either way a crash, quit or the next launch lights it again.
@MainActor
final class PhoneScreenPower {
    static let shared = PhoneScreenPower()

    /// The phone's own display was powered off by Conduit and not yet turned back on.
    var isOff = false

    private init() {}

    /// Every wake, relight and display power command, from any feature, one at a time: a display
    /// power command that overlaps a wake can hang the phone (V2437, 2026-12-23).
    nonisolated private static let lane = SerialLane()

    @discardableResult
    nonisolated static func run(serial: String, _ command: [String], timeout: TimeInterval = 4) async throws -> String {
        try await lane.submit { try await PhoneShell.run(serial: serial, command, timeout: timeout) }.value
    }

    /// Journals, then powers the display off; or powers it on (`power-reset`, `power-on` before
    /// Android 16), then clears the journal flag. Runs off the main actor.
    nonisolated static func apply(off: Bool, serial: String) async throws {
        let guardian = FreeformSettingsGuard.shared
        if off {
            try await guardian.markDisplayPoweredOff(serial: serial)
            do {
                try await run(serial: serial, PhoneShellCommand.displayPowerOff, timeout: PhoneShellCommand.displayPowerTimeout)
            } catch let error as PhoneShellError where error.isUnknownCommand {
                try await guardian.clearDisplayPoweredOff(serial: serial)
                throw PhoneShellError.failed("this phone's Android has no command for it. It works while the Mirror is open.")
            }
        } else {
            try await guardian.powerOnDisplay(serial: serial)
            try await guardian.clearDisplayPoweredOff(serial: serial)
        }
    }

    /// Lights a panel the mirror darkened, or wakes the phone (`PhoneShellCommand.lightScreen`).
    nonisolated static func light(serial: String, wakeIfAsleep: Bool) async throws {
        try await run(serial: serial, PhoneShellCommand.lightScreen(wakeIfAsleep: wakeIfAsleep),
                      timeout: PhoneShellCommand.lightScreenTimeout)
    }

    /// Wakes a sleeping phone, best effort.
    nonisolated static func wake(serial: String) async {
        _ = try? await run(serial: serial, PhoneShellCommand.wakeUp)
    }
}
