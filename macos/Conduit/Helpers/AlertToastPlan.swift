import Foundation

/// What the card of a phone alert offers: one row of buttons, the most useful first. What does not fit stands in
/// the card's menu instead.
public struct AlertToastPlan: Equatable, Sendable {
    public enum Choice: Equatable, Hashable, Sendable {
        case reply
        /// One of the app's own, by its number on the phone.
        case app(UInt8, String)
        case openOnPhone
    }

    /// In the order they are offered. "Dismiss" always has its own place after them.
    public let row: [Choice]
    /// "Open on phone" is in the menu whenever it is not in the row.
    public let opensFromMenu: Bool

    /// The app's own buttons one card offers, and how much of a title fits.
    public static let appActions = 2
    public static let titleLength = 18

    /// - Parameter canOpen: false for a test alert, which stands for no app.
    public init(canReply: Bool, actions: [(index: UInt8, title: String)], canOpen: Bool) {
        var row: [Choice] = canReply ? [.reply] : []
        row += actions.lazy
            .map { ($0.index, $0.title.trimmingCharacters(in: .whitespacesAndNewlines)) }
            .filter { !$0.1.isEmpty }
            .prefix(Self.appActions)
            .map { .app($0.0, Self.short($0.1)) }
        opensFromMenu = canOpen && !row.isEmpty
        if row.isEmpty, canOpen { row = [.openOnPhone] }
        self.row = row
    }

    static func short(_ title: String) -> String {
        guard title.count > titleLength else { return title }
        return title.prefix(titleLength - 1).trimmingCharacters(in: .whitespaces) + "…"
    }

    /// "now", or when it reached the phone: an alert can come late.
    public static func time(postedMs: Int64, now: Date, format: (Date) -> String) -> String {
        let posted = Date(timeIntervalSince1970: Double(postedMs) / 1000)
        return now.timeIntervalSince(posted) < 60 ? "now" : format(posted)
    }

    /// Stands in for an app's icon that is not known: the first letter or digit of its name.
    public static func initial(of app: String) -> String? {
        app.first(where: { $0.isLetter || $0.isNumber }).map { String($0).uppercased() }
    }
}
