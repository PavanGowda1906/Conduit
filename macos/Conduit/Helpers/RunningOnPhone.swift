import Foundation

/// One thing that runs on the phone: a download, a timer, the way home. Memory only; its words never go to a log.
/// (`features/running.rs` says the same on Linux.)
public struct RunningOnPhone: Equatable, Sendable, Identifiable {
    /// In the order they are listed: what one glances at most often comes first.
    public enum Kind: Int, CaseIterable, Sendable {
        case navigation, timer, stopwatch, workout, progress, location, other
    }

    public struct Button: Equatable, Sendable {
        public let index: UInt8
        public let title: String

        public init(index: UInt8, title: String) {
            self.index = index
            self.title = title
        }
    }

    public let key: String
    public let package: String
    public let app: String
    /// Empty when the alert is hidden.
    public let title: String
    public let text: String
    public let kind: Kind
    /// Whole percent; nil without a bar, or when it is only under way.
    public let percent: Int?
    public let isUnderWay: Bool
    public let clockAt: Date?
    public let countsDown: Bool
    public let short: String
    public let buttons: [Button]

    public var id: String { key }

    public init(key: String, package: String, app: String, title: String, text: String, kind: Kind, permille: Int?, isUnderWay: Bool = false,
                clockAt: Date? = nil, countsDown: Bool = false, short: String = "", buttons: [Button] = []) {
        self.key = key
        self.package = package
        self.app = app
        self.title = title
        self.text = text
        self.kind = kind
        percent = permille.map { min(max($0, 0), 1000) / 10 }
        self.isUnderWay = isUnderWay
        // To the second: the same timer told twice is the same timer.
        self.clockAt = clockAt.map { Date(timeIntervalSince1970: $0.timeIntervalSince1970.rounded()) }
        self.countsDown = countsDown
        self.short = short
        // One that wants words is for the Alerts page.
        self.buttons = Array(buttons.filter { !$0.title.trimmingCharacters(in: .whitespaces).isEmpty }.prefix(2))
    }

    public static let heading = "Running on your phone"
    /// On Home until "2 more" is clicked, and in the menu bar's menu.
    public static let mostShown = 3

    /// The same order as long as the same things run, however often they report.
    public static func sorted(_ all: [RunningOnPhone]) -> [RunningOnPhone] {
        all.sorted { ($0.kind.rawValue, $0.key) < ($1.kind.rawValue, $1.key) }
    }

    /// How many lines to show, and the words of the button beside the heading, if it is needed.
    public static func shown(of count: Int, isOpen: Bool) -> (count: Int, button: String?) {
        guard count > mostShown else { return (count, nil) }
        return isOpen ? (count, "Less") : (mostShown, "\(count - mostShown) more")
    }

    /// The line's first words.
    public var name: String { title.isEmpty ? app : title }

    /// Below them: the app first, unless it is the name already. Without what the right end of the line says anyway.
    public var detail: String {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines).replacingOccurrences(of: "\n", with: " ")
        let isNumber = text == short || text.replacingOccurrences(of: " ", with: "") == percent.map { "\($0)%" }
        return [title.isEmpty ? "" : app, isNumber ? "" : text].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    /// The right end: its clock, the app's own few words, or how far it is. A bar for something that only goes on would look full or empty.
    public func value(at now: Date) -> String? {
        if let clockAt {
            return countsDown ? CallClock.text(since: now, now: max(clockAt, now)) : CallClock.text(since: clockAt, now: now)
        }
        if !short.isEmpty { return short }
        return percent.map { "\($0)%" } ?? (isUnderWay ? "In progress" : nil)
    }

    /// When `value` changes next by itself: nothing ticks without a clock, or once a timer is at its end.
    public func nextChange(after now: Date) -> Date? {
        guard let clockAt, !countsDown || clockAt > now else { return nil }
        let off = clockAt.timeIntervalSince(now)
        let part = off - off.rounded(.down)
        return now.addingTimeInterval(part > 0.001 ? part : 1)
    }

    /// In the menu bar's menu.
    public func menuTitle(at now: Date) -> String {
        let name = AlertsList.short(name)
        return value(at: now).map { "\(name) · \($0)" } ?? name
    }

    public func spoken(at now: Date) -> String {
        [name, detail, value(at: now) ?? ""].filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// When its app has no icon here.
    public var symbol: String {
        switch kind {
        case .navigation: "navigation"
        case .timer: "hourglass_top"
        case .stopwatch: "timer"
        case .workout: "directions_run"
        case .progress: "download"
        case .location: "location_on"
        case .other: "pending"
        }
    }
}

/// Lets something through at most once in a while; the last one always comes.
public struct Pace: Sendable {
    public let seconds: TimeInterval
    private var last = Date.distantPast

    public init(seconds: TimeInterval) { self.seconds = seconds }

    /// Nil: now. Otherwise how long to wait.
    public mutating func wait(at now: Date) -> TimeInterval? {
        let left = last.addingTimeInterval(seconds).timeIntervalSince(now)
        if left > 0, left <= seconds { return left }
        last = now
        return nil
    }
}
