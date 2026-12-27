import Foundation

/// What changed for the user, shown once after an update. One file for both apps
/// (`linux/conduit-gtk/data/whatsnew.json`): a new `id` there makes it show again.
public struct WhatsNew: Equatable, Sendable {
    public struct Item: Equatable, Sendable, Identifiable {
        public let icon: String
        public let title: String
        public let text: String
        public var id: String { title }
    }

    /// The day the notes were written, `2026.12.27`: later notes sort after earlier ones.
    public let id: String
    public let items: [Item]

    /// Nil for a file that is no such list.
    public init?(json: Data) {
        guard let file = try? JSONDecoder().decode(File.self, from: json), Self.isId(file.id) else { return nil }
        id = file.id
        items = file.items.filter { $0.only == nil || $0.only == "mac" }.map {
            Item(icon: $0.icon, title: Self.named($0.title), text: Self.named($0.text))
        }
    }

    public enum Decision: Equatable, Sendable {
        case show
        /// Nothing to tell, but the next update is one.
        case remember
        case nothing
    }

    /// `seen`: the id shown or remembered last. `isNewInstall`: Conduit never ran here, so nothing is new.
    /// An older app after a newer one says nothing either.
    public static func decide(current: String, seen: String?, isNewInstall: Bool) -> Decision {
        guard let seen, isId(seen) else { return isNewInstall ? .remember : .show }
        return current > seen ? .show : .nothing
    }

    static func isId(_ text: String) -> Bool {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        return parts.map(\.count) == [4, 2, 2] && parts.allSatisfy { $0.allSatisfy { $0.isASCII && $0.isNumber } }
    }

    private static func named(_ text: String) -> String {
        text.replacingOccurrences(of: "{computer}", with: "this Mac").replacingOccurrences(of: "{search}", with: "⌘K")
    }

    private struct File: Decodable {
        struct Item: Decodable {
            let icon: String
            let title: String
            let text: String
            let only: String?
        }

        let id: String
        let items: [Item]
    }
}
