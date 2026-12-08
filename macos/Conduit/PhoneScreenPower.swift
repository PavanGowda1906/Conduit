import ConduitHelpers
import Foundation

/// The single owner of "the phone's own screen is off" (R-33). The Mirror shortcut and PC Mode's
/// Quick Settings both read and write this one flag, and every power-off goes through the same
/// restore journal (`FreeformSettingsGuard`), so a crash, quit or the next launch turns the
/// display back on whichever path turned it off.
@MainActor
final class PhoneScreenPower {
    static let shared = PhoneScreenPower()

    /// The phone's own display was powered off by Conduit and not yet turned back on.
    var isOff = false

    private init() {}

    /// Journals, then powers the display off; or powers it on (`power-reset`, `power-on` before
    /// Android 16), then clears the journal flag. Runs off the main actor.
    nonisolated static func apply(off: Bool, serial: String) async throws {
        let guardian = FreeformSettingsGuard.shared
        if off {
            try await guardian.markDisplayPoweredOff(serial: serial)
            _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.displayPowerOff)
        } else {
            try await guardian.powerOnDisplay(serial: serial)
            try await guardian.clearDisplayPoweredOff(serial: serial)
        }
    }
}
