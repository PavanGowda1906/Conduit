import ConduitHelpers
import ConduitScrcpy
import Foundation

/// An app's details and size, Force stop and Clear cache, over adb to the paired phone only: the
/// USB serial, else the verified Wireless scrcpy bridge, never a plain `adb`. Commands come from
/// `PhoneShellCommand`. The answers name packages and permissions; they stay in memory and are
/// never logged.
enum PhoneAppInspector {
    private static func phoneSerial() throws -> String {
        guard let serial = AdbTarget.shared.streamingSerial, ScrcpyCommandBuilder.isValidSerial(serial) else {
            throw PhoneAppActions.ActionError.noPhone
        }
        return serial
    }

    private static func tokens(_ build: () throws -> [String]) throws -> [String] {
        do {
            return try build()
        } catch {
            throw PhoneAppActions.ActionError.invalid(.invalidPackage)
        }
    }

    /// nil when the phone does not list the app any more.
    static func details(package: String) async throws -> PhoneAppDetails? {
        let command = try tokens { try PhoneShellCommand.packageDetails(package: package) }
        let out = try await PhoneShell.run(serial: phoneSerial(), command, timeout: 12, outputLimit: 8 * 1024 * 1024,
                                           checkRefusal: false, rejectTruncated: true)
        return PhoneAppDetails.parse(out, package: package)
    }

    /// Every app's size, as Android last measured it.
    static func sizes() async throws -> [String: AppStorageSize] {
        let out = try await PhoneShell.run(serial: phoneSerial(), PhoneShellCommand.diskStats, timeout: 20,
                                           outputLimit: 2 * 1024 * 1024, checkRefusal: false, rejectTruncated: true)
        return AppStorageSize.parse(diskStats: out)
    }

    static func forceStop(package: String) async throws {
        guard PhoneAppCommands.canForceStop(package: package) else {
            throw PhoneAppActions.ActionError.phone("Conduit on the phone keeps this Mac connected, so it can't be stopped from here.")
        }
        let command = try tokens { try PhoneShellCommand.forceStop(package: package) }
        _ = try await PhoneShell.run(serial: phoneSerial(), command, timeout: 20)
    }

    /// Asks this very phone for its Android version first: before Android 14 `pm clear` does not
    /// know "only the cache" and could delete all of the app's data.
    static func clearCache(package: String) async throws {
        let serial = try phoneSerial()
        let version = try await PhoneShell.run(serial: serial, PhoneShellCommand.sdkLevel, timeout: 6)
        guard let sdk = Int(version.trimmingCharacters(in: .whitespacesAndNewlines)),
              sdk >= PhoneShellCommand.clearCacheMinimumSdk else {
            throw PhoneAppActions.ActionError.phone(clearCacheNeedsNewerAndroid)
        }
        let command = try tokens { try PhoneShellCommand.clearCache(package: package, sdk: sdk) }
        guard let r = await AdbRunner.run(["-s", serial, "shell"] + command, timeout: 20) else {
            throw PhoneShellError.adbNotFound
        }
        if r.timedOut { throw PhoneShellError.timedOut }
        if let reason = PhoneAppCommands.packageManagerFailure(r.output) { throw PhoneAppActions.ActionError.phone(reason) }
        guard r.status == 0 else { throw PhoneShellError.failed("adb exited with status \(r.status)") }
    }

    static let clearCacheNeedsNewerAndroid = "Clearing only the cache needs Android 14 or later on the phone."

    /// The phone's display size, or a common one when it does not answer.
    static func displaySize(serial: String) async -> PhoneDisplaySize {
        let out = try? await PhoneShell.run(serial: serial, PhoneShellCommand.displaySize)
        return out.flatMap(PhoneDisplaySize.parse(wmSize:)) ?? .fallback
    }
}
