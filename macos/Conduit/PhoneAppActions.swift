import ConduitHelpers
import ConduitScrcpy
import Foundation

/// App info, uninstall and install for the Apps page, over adb to the paired phone only: the USB
/// serial, else the verified bridge of Screen over Wi-Fi. With neither known it refuses instead of
/// running a plain `adb` that could hit another device. Arguments come from `PhoneAppCommands`.
enum PhoneAppActions {
    enum ActionError: Error, LocalizedError {
        case noPhone
        case invalid(PhoneAppCommands.Failure)
        case phone(String)

        var errorDescription: String? {
            switch self {
            case .noPhone:
                return "This needs the cable, or Screen over Wi-Fi turned on in Settings."
            case .invalid(.invalidPackage): return "Invalid app identifier"
            case .invalid(.protectedPackage): return "Conduit on the phone can't be uninstalled from here."
            case .invalid(.invalidApk): return "Choose an .apk file."
            case .phone(let message): return message
            }
        }
    }

    /// Opens the app's "App info" page on the phone screen.
    static func openAppInfo(package: String) async throws {
        let args = try commands { try PhoneAppCommands.appInfo(package: package) }
        _ = try await exec(args, timeout: 10)
    }

    static func uninstall(package: String) async throws {
        let args = try commands { try PhoneAppCommands.uninstall(package: package) }
        _ = try await exec(args, timeout: 60, checkRefusal: false)
    }

    /// Installs or updates an APK; large files take a while over the Wi-Fi bridge.
    static func install(apkPath: String) async throws {
        let args = try commands { try PhoneAppCommands.install(apkPath: apkPath) }
        _ = try await exec(args, timeout: 600, checkRefusal: false)
    }

    private static func commands(_ build: () throws -> [String]) throws -> [String] {
        do {
            return try build()
        } catch let failure as PhoneAppCommands.Failure {
            throw ActionError.invalid(failure)
        }
    }

    /// Runs `adb -s <serial> <args>`. adb's output stays in memory (shown only as a short reason).
    private static func exec(_ args: [String], timeout: TimeInterval, checkRefusal: Bool = true) async throws -> String {
        guard let serial = AdbTarget.shared.streamingSerial, ScrcpyCommandBuilder.isValidSerial(serial) else {
            throw ActionError.noPhone
        }
        guard let r = await AdbRunner.run(["-s", serial] + args, timeout: timeout, outputLimit: 64 * 1024) else {
            throw ActionError.phone("adb not found")
        }
        if r.timedOut { throw ActionError.phone("The phone did not answer in time") }
        if let reason = PhoneAppCommands.failureReason(r.output) { throw ActionError.phone(reason) }
        let lines = r.output.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        if checkRefusal, let refused = PhoneShellOutput.refusal(in: r.output) {
            throw ActionError.phone(String(refused.prefix(160)))
        }
        guard r.status == 0 else {
            throw ActionError.phone(String((lines.last { !$0.isEmpty } ?? "adb exited with status \(r.status)").prefix(160)))
        }
        return r.output
    }
}
