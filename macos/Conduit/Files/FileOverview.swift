import ConduitHelpers
import Foundation

/// How many photos, videos, songs and documents the phone holds, for the storage popover. The
/// phone counts them; it does not say how much space each kind takes.
@MainActor
final class FileOverview: ObservableObject {
    struct Kind: Identifiable {
        let category: MediaCategory
        let name: String
        let icon: String
        var id: String { name }
    }

    static let kinds = [
        Kind(category: .images, name: "Images", icon: "photo"),
        Kind(category: .videos, name: "Videos", icon: "movie"),
        Kind(category: .audio, name: "Audio", icon: "graphic_eq"),
        Kind(category: .documents, name: "Documents", icon: "description"),
    ]

    @Published private(set) var counts: [String: Int] = [:]
    private var client: ConduitClient?

    func attach(_ client: ConduitClient) {
        counts = [:]
        self.client = client
    }

    func detach() {
        counts = [:]
        client = nil
    }

    /// One question at a time: the phone answers them in turn anyway.
    func load() async {
        guard let client else { return }
        for kind in Self.kinds {
            guard let page = try? await client.mediaQuery(category: kind.category, search: "", offset: 0, limit: 1) else { continue }
            guard client === self.client, !Task.isCancelled else { return }
            counts[kind.name] = Int(page.totalCount)
        }
    }
}
