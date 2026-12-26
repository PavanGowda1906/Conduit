import Foundation

/// Phone commands for an app's Details and for a landscape App Window. Package names are checked
/// here; everything else is a constant.
///
/// The answers describe packages (versions, dates, permission names, byte counts) and the display
/// size, never app content. They stay in memory and are never logged.
extension PhoneShellCommand {
    /// Version, install dates, flags and permission state of one app.
    public static func packageDetails(package: String) throws -> [String] {
        ["dumpsys", "package", try packageArg(package)]
    }

    /// The last size Android measured for every app.
    public static let diskStats = ["dumpsys", "diskstats"]

    /// Stops every process of the app; its data stays.
    public static func forceStop(package: String) throws -> [String] {
        ["am", "force-stop", try packageArg(package)]
    }

    /// The phone's Android version, as an API level.
    public static let sdkLevel = ["getprop", "ro.build.version.sdk"]

    /// `pm clear` learned `--cache-only` in Android 14. An older one may skip the word it does not
    /// know and delete all of the app's data, so the command cannot be built for such a phone.
    public static let clearCacheMinimumSdk = 34

    /// Deletes only the app's cache.
    public static func clearCache(package: String, sdk: Int) throws -> [String] {
        guard sdk >= clearCacheMinimumSdk else { throw Failure.invalidArgument("Android version") }
        return ["pm", "clear", "--cache-only", try packageArg(package)]
    }

    /// The phone's display size (physical, and the override when one is set).
    public static let displaySize = ["wm", "size"]

    private static func packageArg(_ package: String) throws -> String {
        guard AndroidName.isValidPackage(package) else { throw Failure.invalidArgument("package") }
        return package
    }
}

/// The phone's display size, and the virtual display an App Window gets.
public struct PhoneDisplaySize: Equatable, Sendable {
    public let width: Int
    public let height: Int

    public init(width: Int, height: Int) {
        self.width = width
        self.height = height
    }

    /// Used when `wm size` gives no answer (a common 20:9 phone).
    public static let fallback = PhoneDisplaySize(width: 1080, height: 2400)

    /// The size in use from `wm size`: the override when present, else the physical size.
    public static func parse(wmSize output: String) -> PhoneDisplaySize? {
        var physical: PhoneDisplaySize?
        var override: PhoneDisplaySize?
        for raw in output.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if let v = line.value(after: "Physical size:") {
                physical = dimensions(v)
            } else if let v = line.value(after: "Override size:") {
                override = dimensions(v)
            }
        }
        return override ?? physical
    }

    private static func dimensions(_ s: String) -> PhoneDisplaySize? {
        let parts = s.split(separator: "x", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
        guard parts.count == 2, let w = Int(parts[0]), let h = Int(parts[1]),
              (64...16_384).contains(w), (64...16_384).contains(h) else { return nil }
        return PhoneDisplaySize(width: w, height: h)
    }

    /// Wider than tall, whichever way round the phone gave it. Even sizes, as encoders want them.
    public var landscape: PhoneDisplaySize {
        PhoneDisplaySize(width: max(max(width, height) & ~1, 64), height: max(min(width, height) & ~1, 64))
    }
}

/// One app's storage as Android last measured it, in bytes.
public struct AppStorageSize: Equatable, Sendable {
    public let app: UInt64
    public let data: UInt64
    public let cache: UInt64

    public init(app: UInt64, data: UInt64, cache: UInt64) {
        self.app = app
        self.data = data
        self.cache = cache
    }

    /// App and data (the cache is part of data on Android's own screen; it is shown on its own).
    public var total: UInt64 {
        let (sum, overflow) = app.addingReportingOverflow(data)
        return overflow ? .max : sum
    }

    /// Sizes from `dumpsys diskstats`, whose lists go together by index. Invalid names are skipped;
    /// a missing or misaligned list gives nothing rather than wrong numbers.
    public static func parse(diskStats output: String) -> [String: AppStorageSize] {
        var names: [String]?
        var app: [UInt64]?
        var data: [UInt64]?
        var cache: [UInt64]?
        for raw in output.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if let v = line.value(after: "Package Names:") {
                names = items(v).map { $0.trimmingCharacters(in: CharacterSet(charactersIn: "\"")) }
            } else if let v = line.value(after: "App Sizes:") {
                app = numbers(v)
            } else if let v = line.value(after: "App Data Sizes:") {
                data = numbers(v)
            } else if let v = line.value(after: "Cache Sizes:") {
                cache = numbers(v)
            }
        }
        guard let names, let app, app.count == names.count else { return [:] }
        if data?.count != names.count { data = nil }
        if cache?.count != names.count { cache = nil }
        var out: [String: AppStorageSize] = [:]
        for (i, name) in names.enumerated() where AndroidName.isValidPackage(name) {
            let entry = AppStorageSize(app: app[i], data: data?[i] ?? 0, cache: cache?[i] ?? 0)
            // A package listed twice (several users) keeps the larger figure.
            if let known = out[name], known.total >= entry.total { continue }
            out[name] = entry
        }
        return out
    }

    private static func items(_ v: String) -> [String] {
        guard v.hasPrefix("["), v.hasSuffix("]"), v.count >= 2 else { return [] }
        let inner = v.dropFirst().dropLast()
        guard !inner.allSatisfy(\.isWhitespace) else { return [] }
        return inner.split(separator: ",", omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
    }

    private static func numbers(_ v: String) -> [UInt64]? {
        var out: [UInt64] = []
        for item in items(v) {
            guard let n = Int64(item) else { return nil }
            out.append(UInt64(max(n, 0)))
        }
        return out
    }
}

/// What Details shows for one app, from `dumpsys package <package>`.
public struct PhoneAppDetails: Equatable, Sendable {
    /// A permission the app asked the user for, and whether it has it.
    public struct RuntimePermission: Equatable, Sendable {
        public let name: String
        public let granted: Bool

        public init(name: String, granted: Bool) {
            self.name = name
            self.granted = granted
        }
    }

    public var versionName: String?
    public var versionCode: UInt64?
    public var minSdk: Int?
    public var targetSdk: Int?
    /// `yyyy-mm-dd hh:mm:ss`, as the phone prints it.
    public var firstInstall: String?
    public var lastUpdate: String?
    public var installer: String?
    public var isSystem = false
    /// Force-stopped: it does not run until it is opened again.
    public var isStopped = false
    /// Disabled for the phone's main user.
    public var isDisabled = false
    public var requested: [String] = []
    public var runtime: [RuntimePermission] = []

    public init() {}

    /// Longest permission list kept (a few apps ask for hundreds).
    private static let maxPermissions = 400

    private enum Part { case none, requested, runtime }

    /// Reads the `Package [<package>]` block. nil when it is missing: not installed, or an
    /// unexpected answer.
    public static func parse(_ output: String, package: String) -> PhoneAppDetails? {
        let header = "Package [\(package)]"
        let lines = output.split(whereSeparator: \.isNewline)
        guard let start = lines.firstIndex(where: { $0.drop(while: \.isWhitespace).hasPrefix(header) }) else { return nil }
        let baseIndent = indent(lines[start])
        var d = PhoneAppDetails()
        var part = Part.none
        var partIndent = 0
        // Install time, state and permissions are printed per user; only the main user counts.
        var otherUser = false
        for raw in lines[(start + 1)...] {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }
            let ind = indent(raw)
            if ind <= baseIndent { break }
            if part != .none, ind <= partIndent { part = .none }
            switch part {
            case .requested:
                let name = String(line.prefix { $0 != ":" && $0 != " " })
                if d.requested.count < maxPermissions, isPermissionName(name) { d.requested.append(name) }
                continue
            case .runtime:
                if !otherUser, let colon = line.firstIndex(of: ":"), d.runtime.count < maxPermissions {
                    let name = String(line[..<colon])
                    if isPermissionName(name) {
                        d.runtime.append(RuntimePermission(name: name, granted: line[colon...].contains("granted=true")))
                    }
                }
                continue
            case .none:
                break
            }
            if line == "requested permissions:" || line == "runtime permissions:" {
                part = line.hasPrefix("requested") ? .requested : .runtime
                partIndent = ind
                continue
            }
            if line.hasPrefix("User "), line.contains(":") {
                otherUser = !line.hasPrefix("User 0:")
                if otherUser { continue }
                d.isStopped = word(line, "stopped=") == "true"
                // 0 is the default, 1 enabled, 2 and up the kinds of disabled.
                d.isDisabled = word(line, "enabled=").flatMap { Int($0) }.map { $0 >= 2 } ?? false
                continue
            }
            d.versionCode = word(line, "versionCode=").flatMap { UInt64($0) } ?? d.versionCode
            d.minSdk = word(line, "minSdk=").flatMap { Int($0) } ?? d.minSdk
            d.targetSdk = word(line, "targetSdk=").flatMap { Int($0) } ?? d.targetSdk
            if let v = line.value(after: "versionName=") {
                d.versionName = clean(v)
            } else if let v = line.value(after: "firstInstallTime=") {
                if !otherUser { d.firstInstall = clean(v) }
            } else if let v = line.value(after: "lastUpdateTime=") {
                d.lastUpdate = clean(v)
            } else if let v = line.value(after: "installerPackageName=") {
                d.installer = clean(v).flatMap { AndroidName.isValidPackage($0) ? $0 : nil }
            } else if let v = line.value(after: "flags=") {
                d.isSystem = d.isSystem || v.split(separator: " ").contains("SYSTEM")
            }
        }
        return d
    }

    /// What the user allowed, in Android's own words ("Camera", "Location"), each once and in a
    /// fixed order. Permissions without such a word are counted, not named.
    public var grantedGroups: [String] {
        let granted = Set(runtime.filter(\.granted).compactMap { Self.group(of: $0.name) })
        return Self.groupOrder.filter(granted.contains)
    }

    /// Permissions the app asks the user for and does not have.
    public var deniedCount: Int { runtime.filter { !$0.granted }.count }

    private static func indent(_ line: Substring) -> Int { line.prefix(while: \.isWhitespace).count }

    private static func word(_ line: String, _ key: String) -> String? {
        for w in line.split(separator: " ") where w.hasPrefix(key) { return String(w.dropFirst(key.count)) }
        return nil
    }

    /// Trimmed, capped, without control characters; `null` is nothing.
    private static func clean(_ v: String) -> String? {
        let scalars = v.trimmingCharacters(in: .whitespaces).unicodeScalars
            .filter { $0.properties.generalCategory != .control }.prefix(80)
        let out = String(String.UnicodeScalarView(scalars))
        return out.isEmpty || out == "null" ? nil : out
    }

    private static func isPermissionName(_ name: String) -> Bool {
        !name.isEmpty && name.utf8.count <= 200 && name.contains(".")
            && name.utf8.allSatisfy { c in
                (UInt8(ascii: "a")...UInt8(ascii: "z")).contains(c) || (UInt8(ascii: "A")...UInt8(ascii: "Z")).contains(c)
                    || (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(c) || c == UInt8(ascii: ".") || c == UInt8(ascii: "_")
            }
    }

    private static let groupOrder = [
        "Camera", "Microphone", "Location", "Contacts", "Phone", "Call logs", "SMS", "Calendar",
        "Photos and videos", "Music and audio", "Nearby devices", "Physical activity", "Notifications",
    ]

    /// Android's permission group of a permission, by the name its settings show.
    public static func group(of permission: String) -> String? {
        guard let short = permission.value(after: "android.permission.") else { return nil }
        switch short {
        case "CAMERA": return "Camera"
        case "RECORD_AUDIO": return "Microphone"
        case "ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION", "ACCESS_BACKGROUND_LOCATION": return "Location"
        case "READ_CONTACTS", "WRITE_CONTACTS", "GET_ACCOUNTS": return "Contacts"
        case "READ_PHONE_STATE", "READ_PHONE_NUMBERS", "CALL_PHONE", "ANSWER_PHONE_CALLS", "ADD_VOICEMAIL",
             "USE_SIP", "ACCEPT_HANDOVER": return "Phone"
        case "READ_CALL_LOG", "WRITE_CALL_LOG", "PROCESS_OUTGOING_CALLS": return "Call logs"
        case "SEND_SMS", "RECEIVE_SMS", "READ_SMS", "RECEIVE_WAP_PUSH", "RECEIVE_MMS": return "SMS"
        case "READ_CALENDAR", "WRITE_CALENDAR": return "Calendar"
        case "READ_MEDIA_IMAGES", "READ_MEDIA_VIDEO", "READ_MEDIA_VISUAL_USER_SELECTED", "READ_EXTERNAL_STORAGE",
             "WRITE_EXTERNAL_STORAGE": return "Photos and videos"
        case "READ_MEDIA_AUDIO": return "Music and audio"
        case "BLUETOOTH_SCAN", "BLUETOOTH_CONNECT", "BLUETOOTH_ADVERTISE", "NEARBY_WIFI_DEVICES", "UWB_RANGING":
            return "Nearby devices"
        case "ACTIVITY_RECOGNITION", "BODY_SENSORS", "BODY_SENSORS_BACKGROUND": return "Physical activity"
        case "POST_NOTIFICATIONS": return "Notifications"
        default: return nil
        }
    }
}

extension PhoneAppCommands {
    /// Not Conduit's companion: a stopped one cannot answer this Mac until it is opened again.
    public static func canForceStop(package: String) -> Bool {
        AndroidName.isValidPackage(package) && package != companionPackage
    }

    /// Why Android's package manager did not do it; nil only when it said `Success`.
    public static func packageManagerFailure(_ output: String) -> String? {
        if let reason = failureReason(output) { return cap(reason) }
        if let start = output.range(of: "Failure [") {
            let detail = output[start.upperBound...].prefix { $0 != "]" }.trimmingCharacters(in: .whitespacesAndNewlines)
            if detail.hasPrefix("not installed for") { return "The app isn't installed for the phone's main user" }
            return detail.isEmpty ? "The phone refused" : cap(detail)
        }
        if output.split(whereSeparator: \.isNewline).contains(where: { $0.trimmingCharacters(in: .whitespaces) == "Success" }) {
            return nil
        }
        return PhoneShellOutput.refusal(in: output).map(cap) ?? "The phone gave no result"
    }

    private static func cap(_ text: String) -> String {
        let line = text.split(whereSeparator: \.isNewline).first.map { $0.trimmingCharacters(in: .whitespaces) } ?? ""
        return line.count <= 160 ? line : line.prefix(159) + "…"
    }
}

private extension String {
    /// What follows `prefix`, trimmed; nil when the text starts otherwise.
    func value(after prefix: String) -> String? {
        hasPrefix(prefix) ? dropFirst(prefix.count).trimmingCharacters(in: .whitespaces) : nil
    }
}
