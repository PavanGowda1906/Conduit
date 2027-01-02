import Foundation

/// What the Alerts page's search, app filter and grouping go by. Memory only.
public struct AlertFields: Equatable, Sendable {
    public let package: String
    public let appLabel: String
    public let title: String
    public let text: String
    /// "Hide sensitive apps", or the phone itself, keeps the content off this Mac.
    public let isHidden: Bool

    public init(package: String, appLabel: String, title: String, text: String, isHidden: Bool) {
        self.package = package
        self.appLabel = appLabel
        self.title = title
        self.text = text
        self.isHidden = isHidden
    }

    public var appName: String {
        appLabel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? package : appLabel
    }
}

public enum AlertsList {
    /// "3 alerts · 1 ongoing or silent": the same words on Home and on the Alerts page.
    public static func count(alerts: Int, quiet: Int) -> String {
        let first = alerts == 0 ? "No alerts" : alerts == 1 ? "1 alert" : "\(alerts) alerts"
        return quiet == 0 ? first : "\(first) · \(quiet) ongoing or silent"
    }

    /// The phone's screenshot tools: their "Screenshot saved" says what Screenshot Handoff's preview shows,
    /// and lies on top of it. Android's own comes from the system UI, which says many other things too.
    private static let screenshotTools: Set<String> = [
        "com.vivo.smartshot", "com.miui.screenshot", "com.samsung.android.app.smartcapture", "com.oplus.screenshot",
        "com.coloros.screenshot", "com.oneplus.screenshot", "com.realme.screenshot", "com.huawei.screenrecorder",
    ]

    public static func repeatsScreenshot(package: String) -> Bool { screenshotTools.contains(package) }

    /// Every word of the search is in the app's name, its package, the title or the text, whatever
    /// the case or accents. A hidden alert is found by its app only.
    public static func matches(_ alert: AlertFields, query: String) -> Bool {
        let terms = SearchDebounce.terms(query)
        let content = alert.isHidden ? [] : [alert.title, alert.text]
        return SearchDebounce.matches(terms: terms, fields: [alert.appName, alert.package] + content)
    }

    /// Blocks of rows: one with everything, or one per app in the order each app first appears.
    public static func blocks<Item>(_ items: [Item], byApp: Bool, package: (Item) -> String) -> [[Item]] {
        guard byApp else { return items.isEmpty ? [] : [items] }
        var order: [String: Int] = [:]
        var out: [[Item]] = []
        for item in items {
            let p = package(item)
            if let at = order[p] {
                out[at].append(item)
            } else {
                order[p] = out.count
                out.append([item])
            }
        }
        return out
    }

    /// An app's name on a button: at most 22 characters.
    public static func short(_ name: String) -> String {
        name.count <= 22 ? name : name.prefix(21).trimmingCharacters(in: .whitespaces) + "…"
    }

    /// One entry of the app filter.
    public struct App: Equatable, Sendable, Identifiable {
        public let package: String
        public let name: String
        public var id: String { package }

        public init(package: String, name: String) {
            self.package = package
            self.name = name
        }
    }

    /// Each app that has an alert, once, by name.
    public static func apps(_ alerts: [AlertFields]) -> [App] {
        var seen = Set<String>()
        return alerts.filter { seen.insert($0.package).inserted }
            .map { App(package: $0.package, name: $0.appName) }
            .sorted {
                let (a, b) = ($0.name.lowercased(), $1.name.lowercased())
                return a != b ? a < b : $0.package < $1.package
            }
    }

    /// "Left just now", "Left 2 min ago": when an alert went from the phone.
    public static func leftLine(removedMs: Int64, nowMs: Int64) -> String {
        let minutes = max(nowMs - removedMs, 0) / 60_000
        if minutes < 1 { return "Left just now" }
        if minutes < 60 { return "Left \(minutes) min ago" }
        if minutes < 1440 { return "Left \(minutes / 60) h ago" }
        return "Left \(minutes / 1440) d ago"
    }
}

/// Apps whose alerts are listed and never pop up on this Mac. Package names only.
public struct MutedApps: Equatable, Sendable {
    /// Sorted, each once.
    public private(set) var packages: [String]

    public init(_ packages: [String] = []) {
        self.packages = Set(packages.filter(AndroidName.isValidPackage)).sorted()
    }

    public func contains(_ package: String) -> Bool { packages.contains(package) }

    public func setting(_ package: String, muted: Bool) -> MutedApps {
        MutedApps(packages.filter { $0 != package } + (muted ? [package] : []))
    }
}

/// Alerts that left the phone while Conduit runs, newest first. Memory only.
public struct EarlierAlerts<Item> {
    public struct Entry {
        public let key: String
        public let item: Item
        public let removedMs: Int64
        /// It arrived while "Hide sensitive apps" was on, so its app is known not to be one of them
        /// or its content is already hidden.
        public let isChecked: Bool
    }

    public static var maxCount: Int { 100 }

    public private(set) var entries: [Entry] = []

    public init() {}

    /// An older copy of the same alert goes.
    public mutating func remember(_ item: Item, key: String, removedMs: Int64, isChecked: Bool) {
        entries.removeAll { $0.key == key }
        entries.insert(Entry(key: key, item: item, removedMs: removedMs, isChecked: isChecked), at: 0)
        if entries.count > Self.maxCount { entries.removeLast(entries.count - Self.maxCount) }
    }

    /// "Hide sensitive apps" was switched on: only the phone's list says which apps it means, and
    /// these alerts are no longer on it, so what came in before goes.
    public mutating func forgetUnchecked() { entries.removeAll { !$0.isChecked } }

    public mutating func forgetAll() { entries.removeAll() }
}

/// What the shelf needs to know about an alert.
public protocol ListedAlert {
    var key: String { get }
    var postTimeMs: Int64 { get }
    var isOngoing: Bool { get }
    /// A download, a timer: nothing to look back at once it has ended.
    var isRunning: Bool { get }
    /// Its content is kept off this Mac.
    var redacted: Bool { get }
    /// Made here to show how alerts look; the phone does not know it.
    var isTest: Bool { get }
    /// The same alert without its content.
    var covered: Self { get }
}

/// The phone's alerts as this Mac holds them: the ones on the phone now, and the ones that left it.
/// Memory only.
///
/// `hiding` is "Hide sensitive apps". Which apps it means is decided when an alert is read from the
/// phone, so an alert that came in while it was off is marked, and covered once it is on.
public struct AlertShelf<Item: ListedAlert> {
    public private(set) var active: [String: Item] = [:]
    public private(set) var earlier = EarlierAlerts<Item>()
    private var unchecked: Set<String> = []
    /// "Clear all" was pressed: still on the phone, until it is too late to undo it.
    public private(set) var clearing: Set<String> = []

    public init() {}

    /// What the list shows.
    public var shown: [String: Item] { clearing.isEmpty ? active : active.filter { !clearing.contains($0.key) } }

    /// Ongoing ones stay, as the phone keeps them.
    public mutating func startClearing() {
        clearing.formUnion(active.values.filter { !$0.isOngoing }.map(\.key))
    }

    public mutating func bringBack(_ key: String) { clearing.remove(key) }
    public mutating func bringBackAll() { clearing = [] }

    public mutating func keep(_ item: Item, hiding: Bool) {
        // Something new in it, which nobody has seen: it isn't cleared.
        if let old = active[item.key], item.postTimeMs > old.postTimeMs { clearing.remove(item.key) }
        active[item.key] = item
        if hiding || item.redacted || item.isTest {
            unchecked.remove(item.key)
        } else {
            unchecked.insert(item.key)
        }
    }

    /// It left the phone. Ongoing rows and test alerts are not worth keeping.
    public mutating func retire(_ key: String, nowMs: Int64) {
        clearing.remove(key)
        guard let item = active.removeValue(forKey: key) else { return }
        let isChecked = unchecked.remove(key) == nil
        guard !item.isOngoing, !item.isRunning, !item.isTest else { return }
        earlier.remember(item, key: key, removedMs: nowMs, isChecked: isChecked)
    }

    /// The phone's whole list. What is missing from it left while nobody listened.
    public mutating func sync(_ items: [Item], hiding: Bool, nowMs: Int64) {
        let here = Set(items.map(\.key))
        let gone = active.values.filter { !here.contains($0.key) }.sorted { $0.postTimeMs < $1.postTimeMs }
        for item in gone { retire(item.key, nowMs: nowMs) }
        for item in items { keep(item, hiding: hiding) }
    }

    /// The same list read again after `hiding` changed: rows show anew. Which rows there are is up to
    /// the event stream, and a newer version of an alert stays.
    public mutating func show(again items: [Item], hiding: Bool) {
        for item in items {
            guard let shown = active[item.key], shown.postTimeMs <= item.postTimeMs else { continue }
            keep(item, hiding: hiding)
        }
    }

    /// "Hide sensitive apps" was switched on. What came in before is covered at once, whether or not
    /// the phone answers now; the next reading brings back what need not be hidden. Returns the keys
    /// of the covered alerts.
    public mutating func coverUnchecked() -> [String] {
        earlier.forgetUnchecked()
        let keys = unchecked.filter { active[$0] != nil }
        for key in keys { active[key] = active[key]?.covered }
        return Array(keys)
    }

    /// Off the list without a trace.
    public mutating func drop(_ key: String) {
        active[key] = nil
        unchecked.remove(key)
        clearing.remove(key)
    }

    public mutating func forgetEarlier() { earlier.forgetAll() }
}
