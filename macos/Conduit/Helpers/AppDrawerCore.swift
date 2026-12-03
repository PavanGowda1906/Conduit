import CoreGraphics
import Foundation

// Pure App Drawer logic: search matching and the drawer's size over the PC Mode window. No I/O.

/// App Drawer search. A query matches an app when each of its words appears in the app's label or
/// package name, ignoring case, diacritics and character width ("cafe" finds "Café", "maps"
/// finds `com.google.android.apps.maps`). An empty query matches every app.
public enum AppDrawerSearch {
    public static func fold(_ text: String) -> String {
        text.folding(options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive], locale: nil)
    }

    /// Precomputed search key of one app, so filtering never folds the same label twice.
    public static func key(label: String, package: String) -> String {
        fold(label) + "\n" + fold(package)
    }

    /// The query's folded words.
    public static func terms(_ query: String) -> [String] {
        fold(query).split(whereSeparator: { $0.isWhitespace }).map(String.init)
    }

    public static func matches(terms: [String], key: String) -> Bool {
        terms.allSatisfy { key.contains($0) }
    }

    public static func matches(query: String, label: String, package: String) -> Bool {
        matches(terms: terms(query), key: key(label: label, package: package))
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
