import ConduitHelpers
import Foundation

/// Opens an Android app's launcher activity with `adb shell monkey`.
/// `adb shell` joins its arguments into a device-side shell string, so the package name is strictly
/// validated (Java-package grammar only) before it is ever passed; the host side uses an argument array.
enum PhoneAppLauncher {
    enum LaunchError: Error, LocalizedError {
        case invalidPackage
        case adbNotFound
        case failed(Int32)

        var errorDescription: String? {
            switch self {
            case .invalidPackage: return "Invalid app identifier"
            case .adbNotFound: return "adb not found"
            case .failed(let code): return "Couldn't open the app on the phone. It needs USB or Wireless scrcpy (adb status \(code))"
            }
        }
    }

    /// The one package grammar (`AndroidName`, audit 4.2 collapse).
    static func isValidPackage(_ name: String) -> Bool {
        AndroidName.isValidPackage(name)
    }

    /// Runs through the shared runner: never blocks the caller's actor, and a phone that never
    /// answers ends after `timeout` instead of holding the task forever (F-60).
    static func launch(package: String, adbPath: String?, timeout: TimeInterval = 15) async throws {
        guard isValidPackage(package) else { throw LaunchError.invalidPackage }
        guard let adbPath else { throw LaunchError.adbNotFound }
        let args = AdbTarget.shared.streamingSelector
            + ["shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1"]
        guard let out = await ProcessRunner.run(adbPath, args, options: .init(timeout: timeout)) else {
            throw LaunchError.failed(-1)
        }
        guard out.succeeded else { throw LaunchError.failed(out.timedOut ? -1 : out.status) }
    }
}
