import CoreGraphics
import Foundation

// Pure App Drawer logic: search matching and the drawer's size over the PC Mode window. No I/O.

/// What an app is found by, folded once per app and not on every key.
public struct AppSearchKey: Equatable, Sendable {
    let name: String
    let words: [String]
    let initials: String
    let package: String

    public init(label: String, package: String) {
        name = AppDrawerSearch.fold(label)
        words = name.split { !$0.isLetter && !$0.isNumber }.map(String.init)
        initials = String(words.compactMap(\.first))
        self.package = AppDrawerSearch.fold(package)
    }
}

/// App Drawer search, ignoring case, diacritics and character width ("cafe" finds "Café"). The best
/// match comes first (the Linux app's `match_rank`): the app's own name before its package name.
public enum AppDrawerSearch {
    public static func fold(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
    }

    /// The query's folded words.
    public static func terms(_ query: String) -> [String] {
        fold(query).split(whereSeparator: { $0.isWhitespace }).map(String.init)
    }

    public static func matches(terms: [String], key: String) -> Bool {
        terms.allSatisfy { key.contains($0) }
    }

    /// Smaller is better, nil is no match: the name's start, a word's start, initials or the starts of
    /// several words, anywhere in the name, then the package name. `terms` as `terms(_:)` makes them.
    public static func rank(_ app: AppSearchKey, terms: [String]) -> Int? {
        let query = terms.joined(separator: " ")
        if app.name.hasPrefix(query) { return 0 }
        if app.words.contains(where: { $0.hasPrefix(query) }) { return 1 }
        if query.count > 1, app.initials.hasPrefix(query) { return 2 }
        if terms.count > 1, terms.allSatisfy({ t in app.words.contains { $0.hasPrefix(t) } }) { return 2 }
        if app.name.contains(query) { return 3 }
        // Two letters are in the package names of half the apps.
        guard query.count > 2, terms.allSatisfy({ app.name.contains($0) || app.package.contains($0) }) else { return nil }
        return 4
    }

    /// The matching apps, best first; the ones opened last win ties, then the order of `apps`.
    public static func search<App>(_ apps: [App], query: String, recent: [String], key: (App) -> AppSearchKey,
                                   package: (App) -> String) -> [App] {
        let terms = terms(query)
        guard !terms.isEmpty else { return apps }
        let hits = apps.enumerated().compactMap { index, app in
            rank(key(app), terms: terms).map { rank in
                (app: app, order: (rank, recent.firstIndex(of: package(app)) ?? Int.max, index))
            }
        }
        return hits.sorted { $0.order < $1.order }.map(\.app)
    }
}

/// App Drawer filter chips. `all` lists every launchable app, user and system.
public enum AppDrawerFilter: String, CaseIterable, Sendable {
    case all
    case pinned
    case system

    public var title: String {
        switch self {
        case .all: return "All"
        case .pinned: return "Pinned"
        case .system: return "System"
        }
    }

    public func includes(isPinned: Bool, isSystem: Bool) -> Bool {
        switch self {
        case .all: return true
        case .pinned: return isPinned
        case .system: return isSystem
        }
    }
}

/// Size of the App Drawer centred over the PC Mode window (Stitch's centred drawer).
public enum AppDrawerGeometry {
    public static let maxSize = CGSize(width: 1040, height: 680)
    /// Smallest drawer that still shows a header and a few rows (never larger than the area).
    public static let minSize = CGSize(width: 480, height: 360)
    public static let widthFraction: CGFloat = 0.8
    public static let heightFraction: CGFloat = 0.75

    /// 80% of the area's width up to 1040 pt and 75% of its height up to 680 pt, in whole points.
    public static func size(for area: CGRect) -> CGSize {
        func side(_ length: CGFloat, fraction: CGFloat, max cap: CGFloat, min floor: CGFloat) -> CGFloat {
            let length = Swift.max(length, 0)
            let wanted = Swift.min(length * fraction, cap)
            return Swift.max(wanted, Swift.min(floor, length)).rounded(.down)
        }
        return CGSize(width: side(area.width, fraction: widthFraction, max: maxSize.width, min: minSize.width),
                      height: side(area.height, fraction: heightFraction, max: maxSize.height, min: minSize.height))
    }
}
