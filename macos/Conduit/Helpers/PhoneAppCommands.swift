import Foundation

/// Why an app did not open on the phone (`PhoneAppLauncher`).
public enum AppOpening {
    /// `status`: how `adb shell monkey` ended; -1 when the phone never answered.
    public static func failure(status: Int32) -> String {
        switch status {
        // "No activities found to run": nothing of the app is in the launcher.
        case 252: return "This app has no screen to open on the phone."
        case -1: return "Couldn't open the app: the phone did not answer."
        default: return "Couldn't open the app on the phone. It needs the cable, or Screen over Wi-Fi turned on in Settings (adb status \(status))"
        }
    }
}

/// adb arguments (after `-s <serial>`) for the Apps tab's App Info, Uninstall and Install APK
/// actions. Every value placed in a command is validated here; the caller runs them as an argument
/// array, never a host shell string.
public enum PhoneAppCommands {
    public enum Failure: Error, Equatable, Sendable {
        case invalidPackage
        /// Uninstalling the companion would break pairing and every Conduit feature.
        case protectedPackage
        case invalidApk
    }

    /// The Conduit companion; never uninstalled from the Mac.
    public static let companionPackage = "com.conduit.companion"

    /// Opens the app's Android "App info" page on the phone screen. `adb shell` joins its arguments
    /// into a device-side shell string, so the package is restricted to the Java package grammar.
    public static func appInfo(package: String) throws -> [String] {
        guard AndroidName.isValidPackage(package) else { throw Failure.invalidPackage }
        return ["shell", "am", "start", "-a", "android.settings.APPLICATION_DETAILS_SETTINGS",
                "-d", "package:\(package)"]
    }

    public static func canUninstall(package: String, isSystem: Bool) -> Bool {
        AndroidName.isValidPackage(package) && !isSystem && package != companionPackage
    }

    /// Removes the app and its data for every user (`adb uninstall`, not a device shell string).
    public static func uninstall(package: String) throws -> [String] {
        guard AndroidName.isValidPackage(package) else { throw Failure.invalidPackage }
        guard package != companionPackage else { throw Failure.protectedPackage }
        return ["uninstall", package]
    }

    /// Installs or updates (`-r`) a local APK. `--streaming` pipes the bytes to `cmd package install`
    /// so the file name never reaches a device-side shell; the path is a host argv entry only.
    public static func install(apkPath: String) throws -> [String] {
        guard isInstallableApkPath(apkPath) else { throw Failure.invalidApk }
        return ["install", "--streaming", "-r", apkPath]
    }

    /// An absolute `.apk` path with no control characters.
    public static func isInstallableApkPath(_ path: String) -> Bool {
        guard path.hasPrefix("/"), path.lowercased().hasSuffix(".apk"), path.utf8.count <= 4096 else { return false }
        return !path.unicodeScalars.contains { $0.properties.generalCategory == .control }
    }

    /// The `INSTALL_FAILED_*` / `DELETE_FAILED_*` code from adb's output (`Failure [CODE: detail]`),
    /// turned into a short sentence; nil when there is none.
    public static func failureReason(_ output: String) -> String? {
        guard let start = output.range(of: "Failure [") else { return nil }
        let rest = output[start.upperBound...]
        let code = rest.prefix { $0.isUppercase || $0.isNumber || $0 == "_" }
        guard !code.isEmpty else { return nil }
        switch code {
        case "INSTALL_FAILED_UPDATE_INCOMPATIBLE":
            return "A version signed with a different key is installed; uninstall it first"
        case "INSTALL_FAILED_VERSION_DOWNGRADE":
            return "The phone has a newer version of this app"
        case "INSTALL_FAILED_INSUFFICIENT_STORAGE":
            return "Not enough storage on the phone"
        case "INSTALL_FAILED_OLDER_SDK":
            return "This APK needs a newer Android version"
        case "INSTALL_FAILED_NO_MATCHING_ABIS":
            return "This APK doesn't support the phone's processor"
        case "INSTALL_PARSE_FAILED_NO_CERTIFICATES", "INSTALL_PARSE_FAILED_NOT_APK":
            return "This file isn't a valid, signed APK"
        case "INSTALL_FAILED_USER_RESTRICTED", "INSTALL_FAILED_ABORTED":
            return "The phone blocked the install; allow USB installs and confirm on the phone"
        case "DELETE_FAILED_INTERNAL_ERROR":
            return "The phone refused to uninstall this app"
        default:
            return String(code)
        }
    }
}
