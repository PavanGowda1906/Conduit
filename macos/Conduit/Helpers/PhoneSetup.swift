import Foundation

/// One-time phone setup over the trusted USB link, run right after a zero-click USB pairing: the
/// grants Android otherwise asks the user to find in Settings (and that Android 15/16 Restricted
/// Settings blocks for a sideloaded app). The adb shell may grant them; each is read back before
/// it is reported as done (rule 9: never assume it worked). Only fixed arguments, never a string
/// from the phone or the user; every command is `adb -s <serial> ...`.
public enum PhoneSetup {
    public static let package = "com.conduit.companion"
    public static let listenerComponent = "com.conduit.companion/com.conduit.companion.NotificationRelayService"

    public enum Grant: String, CaseIterable, Sendable {
        case notificationAccess = "Notification access"
        case allFilesAccess = "All Files Access"
        case postNotifications = "Notifications"
    }

    /// The same rule as the Rust watcher's USB serials: no `host:port`, mDNS or odd characters.
    public static func isUsbSerial(_ serial: String) -> Bool {
        !serial.isEmpty && serial.count <= 64 && !serial.contains("._tcp")
            && serial.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "_" || $0 == "-") }
    }

    /// adb arguments that read the grant's current state.
    public static func checkArguments(_ grant: Grant, serial: String) -> [String]? {
        guard isUsbSerial(serial) else { return nil }
        switch grant {
        case .notificationAccess: return ["-s", serial, "shell", "settings", "get", "secure", "enabled_notification_listeners"]
        case .allFilesAccess: return ["-s", serial, "shell", "appops", "get", "--uid", package, "MANAGE_EXTERNAL_STORAGE"]
        case .postNotifications: return ["-s", serial, "shell", "dumpsys", "package", package]
        }
    }

    /// adb arguments that grant it.
    public static func grantArguments(_ grant: Grant, serial: String) -> [String]? {
        guard isUsbSerial(serial) else { return nil }
        switch grant {
        case .notificationAccess: return ["-s", serial, "shell", "cmd", "notification", "allow_listener", listenerComponent]
        case .allFilesAccess: return ["-s", serial, "shell", "appops", "set", "--uid", package, "MANAGE_EXTERNAL_STORAGE", "allow"]
        case .postNotifications: return ["-s", serial, "shell", "pm", "grant", package, "android.permission.POST_NOTIFICATIONS"]
        }
    }

    /// Whether the check output shows the grant in place.
    public static func isGranted(_ grant: Grant, checkOutput: String) -> Bool {
        switch grant {
        case .notificationAccess:
            return checkOutput.split(whereSeparator: { $0 == ":" || $0.isNewline })
                .contains { $0.trimmingCharacters(in: .whitespaces) == listenerComponent
                    || $0.trimmingCharacters(in: .whitespaces) == "com.conduit.companion/.NotificationRelayService" }
        case .allFilesAccess:
            // `Uid mode: MANAGE_EXTERNAL_STORAGE: allow` (or the package line on older builds).
            return checkOutput.split(whereSeparator: \.isNewline).contains { line in
                line.contains("MANAGE_EXTERNAL_STORAGE: allow")
            }
        case .postNotifications:
            return checkOutput.contains("android.permission.POST_NOTIFICATIONS: granted=true")
        }
    }
}
