import ConduitHelpers
import Foundation

/// The notes about this version, and whether they are still to be shown. They come up with the first
/// Workspace window after an update, never with a quiet start in the menu bar.
@MainActor
final class WhatsNewStore {
    /// Nil when the file is missing (`swift run`).
    let notes: WhatsNew? = Bundle.main.url(forResource: "whatsnew", withExtension: "json")
        .flatMap { try? Data(contentsOf: $0) }.flatMap(WhatsNew.init(json:))

    private(set) var isDue = false
    private let defaults = UserDefaults.standard

    /// Called before anything else of the launch writes a setting.
    func launched() {
        guard let notes else { return }
        let seen = defaults.string(forKey: DefaultsKey.whatsNewSeen.rawValue)
        switch WhatsNew.decide(current: notes.id, seen: seen, isNewInstall: !hasRunBefore) {
        case .show: isDue = true
        case .remember: markSeen()
        case .nothing: break
        }
    }

    func markSeen() {
        isDue = false
        guard let notes else { return }
        defaults.set(notes.id, forKey: DefaultsKey.whatsNewSeen.rawValue)
    }

    /// Versions before the first notes left one of these behind.
    private var hasRunBefore: Bool {
        let traces = ["NSWindow Frame ConduitWorkspaceFrame", DefaultsKey.lastLanHost.rawValue,
                      DefaultsKey.pairedPhones.rawValue, DefaultsKey.loginItemDecided.rawValue]
        return traces.contains { defaults.object(forKey: $0) != nil }
    }
}
