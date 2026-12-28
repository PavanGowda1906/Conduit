import Foundation

/// The words of the Apps page's cards and an app's Details.
public enum AppDetailsText {
    /// "512 bytes", "48 KB", "48.2 MB", "1.3 GB" (decimal units, as Android's own storage page).
    public static func size(_ bytes: UInt64) -> String {
        let b = Double(bytes)
        if b < 1e3 { return "\(bytes) bytes" }
        if b < 1e6 { return String(format: "%.0f KB", b / 1e3) }
        if b < 1e9 { return String(format: "%.1f MB", b / 1e6) }
        return String(format: "%.1f GB", b / 1e9)
    }

    public static func count(_ n: Int, _ one: String, _ many: String) -> String { "\(n) \(n == 1 ? one : many)" }

    /// When an app was last updated: "Today", "3 days ago", "2 months ago".
    public static func ago(_ thenMs: Int64, now nowMs: Int64) -> String {
        guard thenMs > 0 else { return "Installed" }
        let days = Int(max(nowMs - thenMs, 0) / 86_400_000)
        switch days {
        case 0: return "Today"
        case 1: return "Yesterday"
        case 2...6: return "\(days) days ago"
        case 7...29: return count(days / 7, "week", "weeks") + " ago"
        case 30...364: return count(days / 30, "month", "months") + " ago"
        default: return "Over a year ago"
        }
    }

    /// `2026-12-01 10:00:00` -> `2026-12-01`.
    public static func datePart(_ s: String) -> String {
        s.split(whereSeparator: \.isWhitespace).first.map(String.init) ?? s
    }

    /// Who installed the app.
    public static func source(installer: String?, isSystem: Bool) -> String {
        switch installer {
        case "com.android.vending": return "Google Play Store"
        case "com.bbk.appstore", "com.vivo.appstore": return "vivo App Store"
        case "com.sec.android.app.samsungapps": return "Galaxy Store"
        case "org.fdroid.fdroid": return "F-Droid"
        case "com.android.shell": return "Installed over adb"
        case "com.android.packageinstaller", "com.google.android.packageinstaller": return "Installed from a file"
        case let other?: return other
        case nil: return isSystem ? "Preinstalled" : "Unknown"
        }
    }

    /// An Android API level as its release name.
    public static func android(_ sdk: Int) -> String {
        switch sdk {
        case 37: return "Android 17"
        case 36: return "Android 16"
        case 35: return "Android 15"
        case 34: return "Android 14"
        case 33: return "Android 13"
        case 32: return "Android 12L"
        case 31: return "Android 12"
        case 30: return "Android 11"
        case 29: return "Android 10"
        case 28: return "Android 9"
        case 27: return "Android 8.1"
        case 26: return "Android 8.0"
        case 25: return "Android 7.1"
        case 24: return "Android 7.0"
        case 23: return "Android 6.0"
        case 22: return "Android 5.1"
        case 21: return "Android 5.0"
        default: return "API \(sdk)"
        }
    }

    public struct Row: Equatable, Sendable, Identifiable {
        public let name: String
        public let value: String
        public var id: String { name }

        public init(_ name: String, _ value: String) {
            self.name = name
            self.value = value
        }
    }

    /// What is known about an app; more once the phone has answered (`details`).
    public static func about(version listed: String, lastUpdateMs: Int64, isSystem: Bool, details d: PhoneAppDetails?,
                             now nowMs: Int64) -> [Row] {
        var rows: [Row] = []
        let version: String
        switch (d?.versionName, d?.versionCode) {
        case let (name?, code?): version = "\(name) (\(code))"
        case let (name?, nil): version = name
        case let (nil, code?): version = "build \(code)"
        case (nil, nil): version = listed.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        if !version.isEmpty { rows.append(Row("Version", version)) }
        let when = ago(lastUpdateMs, now: nowMs)
        rows.append(Row("Updated", d?.lastUpdate.map { "\(when) · \(datePart($0))" } ?? when))
        guard let d else { return rows }
        if let first = d.firstInstall { rows.append(Row("Installed", datePart(first))) }
        rows.append(Row("Source", source(installer: d.installer, isSystem: d.isSystem || isSystem)))
        if let target = d.targetSdk {
            rows.append(Row("Made for", android(target) + (d.minSdk.map { ", runs on \(android($0)) and later" } ?? "")))
        }
        rows.append(Row("Status", d.isDisabled ? "Disabled" : d.isStopped ? "Stopped (starts when opened)" : "Ready"))
        return rows
    }

    /// "12 permissions requested · 3 not allowed".
    public static func permissions(_ d: PhoneAppDetails) -> String {
        let asked = count(d.requested.count, "permission requested", "permissions requested")
        return d.deniedCount > 0 ? "\(asked) · \(d.deniedCount) not allowed" : asked
    }

    /// The line under an app's name: its version, or what the order goes by, then its package.
    public static func cardLine(package: String, version: String, lastUpdateMs: Int64, sort: AppSort, total: UInt64?,
                                now nowMs: Int64) -> String {
        let version = version.trimmingCharacters(in: .whitespacesAndNewlines)
        let first: String
        if sort == .size, let total {
            first = size(total)
        } else if sort == .recent, lastUpdateMs > 0 {
            first = "Updated \(ago(lastUpdateMs, now: nowMs).lowercased())"
        } else if !version.isEmpty {
            first = "v\(version)"
        } else {
            return package
        }
        return "\(first) · \(package)"
    }
}
