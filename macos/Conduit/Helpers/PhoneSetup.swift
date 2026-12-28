import Foundation

/// One-time phone setup over the trusted USB link, run right after a zero-click USB pairing: the
/// grants Android otherwise asks the user to find in Settings (and that Android 15/16 Restricted
/// Settings blocks for a sideloaded app). The adb shell may grant them; each is read back before
/// it is reported as done (rule 9: never assume it worked). Only fixed arguments, never a string
/// from the phone or the user; every command is `adb -s <serial> ...`.
public enum PhoneSetup {
    public static let package = "com.conduit.companion"
    public static let listenerComponent = "com.conduit.companion/com.conduit.companion.NotificationRelayService"

    public static let inputService = "com.conduit.companion/com.conduit.companion.ConduitInputAccessibilityService"
    static let inputServiceShort = "com.conduit.companion/.ConduitInputAccessibilityService"

    public enum Grant: String, CaseIterable, Sendable, Identifiable {
        case notificationAccess = "Notification access"
        case allFilesAccess = "All Files Access"
        /// Android 9 and 10: the storage permission stands where All Files Access is later.
        case storage = "Files and photos"
        case postNotifications = "Notifications"
        case batteryUnrestricted = "Unrestricted battery"
        /// Xiaomi, Redmi and POCO: without it Conduit stays closed after an update or a restart.
        case autostart = "Start by itself"
        case screenWake = "Wake the phone for a mirror"
        case nearbyDevices = "Nearby devices (Bluetooth finder)"
        case wirelessDebuggingKeeper = "Keep Wireless debugging on"
        case screenCaptureNoPrompt = "Mirror without a tap on the phone"
        case conduitInput = "Control and type from the Mac"
        case camera = "Phone camera"

        public var id: String { rawValue }

        /// Silent screen capture, remote input and the camera: only when the user clicks to set them up,
        /// never as part of the automatic run after a USB pairing.
        public var needsExplicitConsent: Bool { [.screenCaptureNoPrompt, .conduitInput, .camera].contains(self) }

        /// What the automatic post-pairing setup grants.
        public static var automatic: [Grant] { allCases.filter { !$0.needsExplicitConsent } }

        /// The Android versions that have it. Older ones list it for the app and never grant it.
        func exists(onSdk sdk: Int) -> Bool {
            switch self {
            case .postNotifications: return sdk >= 33
            case .nearbyDevices: return sdk >= 31
            // Wireless debugging came with Android 11, like All Files Access.
            case .allFilesAccess, .wirelessDebuggingKeeper: return sdk >= 30
            case .storage: return sdk < 30
            default: return true
            }
        }
    }

    // MARK: Which Android

    public static func needed(sdk: Int, xiaomi: Bool = false) -> [Grant] {
        Grant.allCases.filter { $0.exists(onSdk: sdk) && (xiaomi || $0 != .autostart) }
    }

    public static func systemArguments(serial: String, allowBridge: Bool = false) -> [String]? {
        guard usable(serial, allowBridge: allowBridge) else { return nil }
        // Constants only; `adb shell` hands the phone's sh one line.
        return ["-s", serial, "shell",
                "getprop ro.build.version.sdk; getprop ro.miui.ui.version.name; getprop ro.mi.os.version.name"]
    }

    /// The Android version, and whether it is Xiaomi's (MIUI or HyperOS).
    public static func system(_ output: String) -> (sdk: Int, xiaomi: Bool)? {
        let lines = output.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
        guard let first = lines.first, let sdk = Int(first) else { return nil }
        return (sdk, lines.dropFirst().contains { !$0.isEmpty })
    }

    /// MIUI's own app-op for "Autostart"; it has a number but no name.
    static let autostartOp = "10008"

    // MARK: Reading the answers

    /// adb itself could not get through, which says nothing about the phone's answer. Right after a pairing its adb
    /// starts anew once, when Wireless scrcpy is armed.
    public static func brokeOff(succeeded: Bool, error: String) -> Bool {
        !succeeded && ["adb: ", "error: "].contains { error.hasPrefix($0 + "device") || error.hasPrefix($0 + "closed") || error.hasPrefix($0 + "no devices") }
    }

    /// Whether it is in place; nil when the phone gave no answer to go by.
    public static func state(_ grant: Grant, succeeded: Bool, output: String, error: String) -> Bool? {
        // An app-op this Android does not have: nothing to grant there. It says so as an error.
        if !succeeded { return (output + error).contains("Unknown operation") ? true : nil }
        return isGranted(grant, checkOutput: output)
    }

    /// One question without an answer is something left to do; only a phone that is gone ends it all.
    public static func result(asked: [Grant], answers: [Grant: Bool], stillThere: Bool) -> [Grant: Bool] {
        if answers.count < asked.count, !stillThere { return [:] }
        return Dictionary(uniqueKeysWithValues: asked.map { ($0, answers[$0] ?? false) })
    }

    /// A USB serial, or (only when the user asked, `allowBridge`) Conduit's verified encrypted
    /// bridge `127.0.0.1:<port>`.
    static func usable(_ serial: String, allowBridge: Bool) -> Bool {
        isUsbSerial(serial) || (allowBridge && WirelessScrcpy.isBridgeSerial(serial))
    }

    /// The same rule as the Rust watcher's USB serials: no `host:port`, mDNS or odd characters.
    public static func isUsbSerial(_ serial: String) -> Bool {
        !serial.isEmpty && serial.count <= 64 && !serial.contains("._tcp")
            && serial.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "." || $0 == "_" || $0 == "-") }
    }

    /// adb arguments that read the grant's current state.
    public static func checkArguments(_ grant: Grant, serial: String, allowBridge: Bool = false) -> [String]? {
        guard usable(serial, allowBridge: allowBridge) else { return nil }
        switch grant {
        case .batteryUnrestricted: return ["-s", serial, "shell", "dumpsys", "deviceidle", "whitelist"]
        case .autostart: return ["-s", serial, "shell", "appops", "get", package, autostartOp]
        case .screenWake: return ["-s", serial, "shell", "appops", "get", package, "TURN_SCREEN_ON"]
        case .screenCaptureNoPrompt: return ["-s", serial, "shell", "appops", "get", package, "PROJECT_MEDIA"]
        case .nearbyDevices, .wirelessDebuggingKeeper: return ["-s", serial, "shell", "dumpsys", "package", package]
        case .conduitInput: return ["-s", serial, "shell", "settings", "get", "secure", "enabled_accessibility_services"]
        case .notificationAccess: return ["-s", serial, "shell", "settings", "get", "secure", "enabled_notification_listeners"]
        case .allFilesAccess: return ["-s", serial, "shell", "appops", "get", "--uid", package, "MANAGE_EXTERNAL_STORAGE"]
        case .storage, .postNotifications, .camera: return ["-s", serial, "shell", "dumpsys", "package", package]
        }
    }

    /// adb arguments that grant it. `current` is the check output, needed for Conduit Input (the
    /// phone's other accessibility services are kept); nil when it holds anything but component
    /// names, so nothing unexpected ever reaches the shell.
    public static func grantArguments(_ grant: Grant, serial: String, allowBridge: Bool = false,
                                      current: String = "") -> [String]? {
        guard usable(serial, allowBridge: allowBridge) else { return nil }
        switch grant {
        case .batteryUnrestricted: return ["-s", serial, "shell", "cmd", "deviceidle", "whitelist", "+\(package)"]
        case .autostart:
            // Twice: MIUI allows it by default, and Android drops an entry that goes back to the default. Reading
            // it then says "No operations.", as if nothing was allowed. The second call writes it down again.
            let once = "appops set \(package) \(autostartOp) allow"
            return ["-s", serial, "shell", "\(once); \(once)"]
        case .screenWake: return ["-s", serial, "shell", "appops", "set", package, "TURN_SCREEN_ON", "allow"]
        case .screenCaptureNoPrompt: return ["-s", serial, "shell", "appops", "set", package, "PROJECT_MEDIA", "allow"]
        case .wirelessDebuggingKeeper:
            return ["-s", serial, "shell", "pm", "grant", package, "android.permission.WRITE_SECURE_SETTINGS"]
        case .nearbyDevices:
            // Constants only; `adb shell` hands the phone's sh one line.
            return ["-s", serial, "shell", "pm grant \(package) android.permission.BLUETOOTH_ADVERTISE;"
                        + " pm grant \(package) android.permission.BLUETOOTH_CONNECT"]
        case .conduitInput:
            let list = current.trimmingCharacters(in: .whitespacesAndNewlines)
            let existing = list == "null" ? "" : list
            guard existing.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "._/$:".contains($0)) }) else {
                return nil
            }
            let next = existing.isEmpty ? inputService : "\(existing):\(inputService)"
            // Validated above (letters, digits, . _ / $ :), so the single quotes hold.
            return ["-s", serial, "shell", "settings put secure enabled_accessibility_services '\(next)';"
                        + " settings put secure accessibility_enabled 1"]
        case .notificationAccess: return ["-s", serial, "shell", "cmd", "notification", "allow_listener", listenerComponent]
        case .allFilesAccess: return ["-s", serial, "shell", "appops", "set", "--uid", package, "MANAGE_EXTERNAL_STORAGE", "allow"]
        case .storage:
            // Constants only; `adb shell` hands the phone's sh one line.
            return ["-s", serial, "shell", "pm grant \(package) android.permission.READ_EXTERNAL_STORAGE;"
                        + " pm grant \(package) android.permission.WRITE_EXTERNAL_STORAGE"]
        case .postNotifications: return ["-s", serial, "shell", "pm", "grant", package, "android.permission.POST_NOTIFICATIONS"]
        case .camera: return ["-s", serial, "shell", "pm", "grant", package, "android.permission.CAMERA"]
        }
    }

    /// Whether the check output shows the grant in place.
    public static func isGranted(_ grant: Grant, checkOutput: String) -> Bool {
        switch grant {
        case .batteryUnrestricted:
            return checkOutput.contains(",\(package),")
        case .autostart:
            return checkOutput.contains("(\(autostartOp)): allow")
        case .screenWake:
            // Before Android 14 there is no such app-op: nothing to grant.
            return checkOutput.contains("TURN_SCREEN_ON: allow") || checkOutput.contains("Unknown operation")
        case .screenCaptureNoPrompt:
            return checkOutput.contains("PROJECT_MEDIA: allow")
        case .wirelessDebuggingKeeper:
            return checkOutput.contains("android.permission.WRITE_SECURE_SETTINGS: granted=true")
        case .nearbyDevices:
            // Before Android 12 the permissions do not exist (the beacon needs none).
            guard checkOutput.contains("android.permission.BLUETOOTH_ADVERTISE") else { return true }
            return checkOutput.contains("android.permission.BLUETOOTH_ADVERTISE: granted=true")
                && checkOutput.contains("android.permission.BLUETOOTH_CONNECT: granted=true")
        case .conduitInput:
            return checkOutput.split(whereSeparator: { $0 == ":" || $0.isNewline })
                .contains { let c = $0.trimmingCharacters(in: .whitespaces); return c == inputService || c == inputServiceShort }
        case .notificationAccess:
            return checkOutput.split(whereSeparator: { $0 == ":" || $0.isNewline })
                .contains { $0.trimmingCharacters(in: .whitespaces) == listenerComponent
                    || $0.trimmingCharacters(in: .whitespaces) == "com.conduit.companion/.NotificationRelayService" }
        case .allFilesAccess:
            // `Uid mode: MANAGE_EXTERNAL_STORAGE: allow` (or the package line on older builds).
            return checkOutput.split(whereSeparator: \.isNewline).contains { line in
                line.contains("MANAGE_EXTERNAL_STORAGE: allow")
            }
        case .storage:
            return checkOutput.contains("android.permission.WRITE_EXTERNAL_STORAGE: granted=true")
        case .postNotifications:
            return checkOutput.contains("android.permission.POST_NOTIFICATIONS: granted=true")
        case .camera:
            return checkOutput.contains("android.permission.CAMERA: granted=true")
        }
    }
}
