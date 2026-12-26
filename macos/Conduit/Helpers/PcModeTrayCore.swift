import Foundation

// Pure pieces of the PC Mode system tray and Quick Settings: the bell's unread count and the
// short status strings. No I/O; `PcModeTrayController` feeds them.

/// Which phone notifications the user has not looked at yet. Memory only: a notification counts as
/// seen once the notifications popover was open while it was active, and becomes unread again when
/// the app posts a newer version under the same key (a new message in the same conversation).
public struct NotificationUnread: Equatable, Sendable {
    /// Notification key -> the post time that was on screen when it was seen.
    public private(set) var seen: [String: Int64] = [:]

    public init() {}

    /// `active`: key -> post time (ms) of every active notification that is not ongoing. Keys that
    /// are gone are forgotten; while `viewing`, every active notification counts as seen. Returns
    /// the unread count.
    public mutating func update(active: [String: Int64], viewing: Bool) -> Int {
        seen = seen.filter { active[$0.key] != nil }
        if viewing {
            for (key, posted) in active { seen[key] = posted }
            return 0
        }
        return active.reduce(0) { count, entry in
            guard let at = seen[entry.key], at >= entry.value else { return count + 1 }
            return count
        }
    }

    public mutating func reset() {
        seen = [:]
    }
}

public enum PcModeTrayText {
    /// The bell badge: `1` ... `99`, then `99+`; nil when there is nothing unread.
    public static func badge(_ count: Int) -> String? {
        guard count > 0 else { return nil }
        return count > 99 ? "99+" : String(count)
    }

    /// Quick Settings header line, e.g. `USB · 60 Hz · 82%`. Unknown parts are left out.
    public static func statusLine(route: String?, refreshRate: Int?, batteryPercent: Int?) -> String {
        var parts: [String] = []
        if let route, !route.isEmpty { parts.append(route) }
        if let refreshRate, refreshRate > 0 { parts.append("\(refreshRate) Hz") }
        if let batteryPercent, (0...100).contains(batteryPercent) { parts.append("\(batteryPercent)%") }
        return parts.joined(separator: " · ")
    }

    /// `Display #42 · 2928 × 1744`.
    public static func displayLine(id: Int, width: Int, height: Int) -> String {
        "Display #\(id) · \(width) × \(height)"
    }

    /// Material Symbols battery glyph for a level: the charging glyph while charging, an alert at
    /// 5% or less, otherwise 0 to 6 bars, full from 95%.
    public static func batteryIconName(percent: Int, charging: Bool) -> String {
        if charging { return "battery_charging_full" }
        let p = max(0, min(100, percent))
        if p <= 5 { return "battery_alert" }
        if p >= 95 { return "battery_full" }
        return "battery_\(p * 7 / 100)_bar"
    }
}
