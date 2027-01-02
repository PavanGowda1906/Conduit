import Foundation

/// The Apps page's order. Remembered by its raw value.
public enum AppSort: String, CaseIterable, Sendable {
    case name
    case recent
    case size

    /// Anything unknown reads as Name.
    public init(stored: String?) {
        self = stored.flatMap(AppSort.init(rawValue:)) ?? .name
    }

    public var title: String {
        switch self {
        case .name: return "Name"
        case .recent: return "Recent"
        case .size: return "Size"
        }
    }

    public var explanation: String {
        switch self {
        case .name: return "From A to Z"
        case .recent: return "Apps opened from Conduit first, then recently updated"
        case .size: return "App and data, as Android last measured it"
        }
    }
}

/// What the order goes by, taken from one app of the phone's list.
public struct AppSortKey: Equatable, Sendable {
    public let package: String
    public let label: String
    public let lastUpdateMs: Int64

    public init(package: String, label: String, lastUpdateMs: Int64) {
        self.package = package
        self.label = label
        self.lastUpdateMs = lastUpdateMs
    }

    /// Its label, or the package when the label is blank.
    public var displayName: String {
        label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? package : label
    }
}

public enum AppListOrder {
    /// Name: A to Z. Recent: opened from Conduit (newest first), then updated (newest first).
    /// Size: largest first, unmeasured apps last. Ties go by name, then package. Pinned apps stand
    /// before the others, in the same order among themselves.
    /// - Parameters:
    ///   - recents: packages opened from Conduit, newest first.
    ///   - totals: app and data, in bytes.
    public static func sorted<App>(
        _ apps: [App],
        by sort: AppSort,
        recents: [String] = [],
        totals: [String: UInt64] = [:],
        pinned: [String] = [],
        key: (App) -> AppSortKey
    ) -> [App] {
        let rank = Dictionary(recents.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        let pins = Set(pinned)
        let rows = apps.map { app -> Row<App> in
            let k = key(app)
            return Row(app: app, package: k.package, name: k.displayName.lowercased(), updated: k.lastUpdateMs,
                       recent: rank[k.package], total: totals[k.package], isPinned: pins.contains(k.package))
        }
        return rows.sorted { a, b in
            if a.isPinned != b.isPinned { return a.isPinned }
            switch sort {
            case .name:
                break
            case .recent:
                if a.recent != b.recent { return (a.recent ?? .max) < (b.recent ?? .max) }
                if a.updated != b.updated { return a.updated > b.updated }
            case .size:
                if a.total != b.total {
                    guard let ta = a.total else { return false }
                    guard let tb = b.total else { return true }
                    return ta > tb
                }
            }
            return a.name != b.name ? a.name < b.name : a.package < b.package
        }.map(\.app)
    }

    private struct Row<App> {
        let app: App
        let package: String
        let name: String
        let updated: Int64
        let recent: Int?
        let total: UInt64?
        let isPinned: Bool
    }
}

/// Short lists of package names the app remembers. Only valid names get in.
public enum PackageList {
    public static let maxPinned = 8
    public static let maxRecent = 12
    public static let maxOnMac = 200

    /// Valid names, each once, at most `max`.
    public static func clean(_ packages: [String], max: Int) -> [String] {
        var out: [String] = []
        for p in packages where out.count < max && AndroidName.isValidPackage(p) && !out.contains(p) {
            out.append(p)
        }
        return out
    }

    /// Pins or unpins `package`. Pinning appends; a full list is returned unchanged.
    public static func toggled(_ package: String, in list: [String], max: Int) -> [String] {
        if list.contains(package) { return list.filter { $0 != package } }
        guard list.count < max, AndroidName.isValidPackage(package) else { return list }
        return list + [package]
    }

    /// `package` moved to the front, at most `max` entries.
    public static func pushed(_ package: String, onto list: [String], max: Int) -> [String] {
        guard AndroidName.isValidPackage(package) else { return list }
        return Array(([package] + list.filter { $0 != package }).prefix(max))
    }
}

/// Package names remembered for each paired phone: peer id -> packages.
public struct PackagesByPhone: Equatable, Sendable {
    public private(set) var phones: [String: [String]]

    public init(_ phones: [String: [String]] = [:]) { self.phones = phones }

    /// From the settings; unknown shapes read as nothing.
    public init(stored: [String: Any]?, max: Int) {
        phones = (stored ?? [:]).compactMapValues { value in
            let clean = PackageList.clean((value as? [Any] ?? []).compactMap { $0 as? String }, max: max)
            return clean.isEmpty ? nil : clean
        }
    }

    public func packages(for peer: String?) -> [String] { peer.flatMap { phones[$0] } ?? [] }

    public var all: Set<String> { Set(phones.values.joined()) }

    /// Without these, on every phone.
    public func without(_ gone: Set<String>) -> PackagesByPhone {
        PackagesByPhone(phones.compactMapValues { list in
            let left = list.filter { !gone.contains($0) }
            return left.isEmpty ? nil : left
        })
    }

    public func setting(_ packages: [String], for peer: String) -> PackagesByPhone {
        var next = phones
        next[peer] = packages.isEmpty ? nil : packages
        return PackagesByPhone(next)
    }

    /// `old` turned out to be the phone now known as `new`: its list goes with it, unless there is one already.
    public func moving(_ old: String, to new: String) -> PackagesByPhone {
        guard let list = phones[old] else { return self }
        return setting([], for: old).setting(phones[new] ?? list, for: new)
    }

    /// Forgets phones that are no longer paired.
    public func keeping(_ paired: [String]) -> PackagesByPhone {
        PackagesByPhone(phones.filter { paired.contains($0.key) })
    }
}
