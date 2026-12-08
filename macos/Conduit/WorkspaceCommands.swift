import Combine
import ConduitHelpers
import SwiftUI

/// Lets menu bar shortcuts drive the Workspace: which section is showing, Focus Search, and the
/// Settings shortcut editor's recording state (Carbon hot keys pause while it records).
///
/// Long-lived (owned by `AppEnvironment`): the Workspace's view tree is released when its window
/// closes (Task 12, amendment A2), so the last section, the Apps search and a Focus Search asked
/// for before the view exists are kept here and picked up by the next view.
@MainActor
final class WorkspaceCommands: ObservableObject {
    enum Request: Equatable {
        case focusSearch
    }

    /// Fires when a shortcut asks for a section; `WorkspaceView` then takes `pendingSection`.
    let sectionRequests = PassthroughSubject<Void, Never>()
    /// The section on screen (Refresh and Focus Search act there; a reopened Workspace starts on
    /// it), a section asked for before the window exists, and a pending Focus Search (A2).
    private var navigation = WorkspaceNavigation<WorkspaceView.Section>(initial: .home)
    var currentSection: WorkspaceView.Section { navigation.currentSection }
    /// The Apps tab's search text, kept across window close and reopen.
    var appSearchText = ""
    /// One-shot requests for the visible section.
    let requests = PassthroughSubject<Request, Never>()
    /// The Settings editor is recording a shortcut.
    @Published var isRecordingShortcut = false
    /// Mirror Mode / PC Mode shortcuts macOS refused the last time their scope was active.
    @Published var unavailableHotkeys: Set<ShortcutAction> = []

    func show(_ section: WorkspaceView.Section) {
        navigation.request(section)
        sectionRequests.send()
    }

    func takePendingSection() -> WorkspaceView.Section? {
        navigation.takePendingSection()
    }

    func sectionDidAppear(_ section: WorkspaceView.Section) {
        navigation.didShow(section)
    }

    /// ⌘F: kept until a search field takes it, then announced to the views already on screen.
    func requestFocusSearch() {
        navigation.requestFocusSearch()
        requests.send(.focusSearch)
    }

    var hasPendingFocusSearch: Bool { navigation.pendingFocusSearch }

    /// A search field (or Settings' shortcut search) takes a pending ⌘F. True once per request.
    func takePendingFocusSearch() -> Bool {
        navigation.takeFocusSearch()
    }
}

extension WorkspaceView.Section {
    /// The App Navigation shortcut that opens this section (⌘1–⌘7 by default).
    var shortcutAction: ShortcutAction {
        switch self {
        case .home: return .showHome
        case .files: return .showFiles
        case .apps: return .showApps
        case .alerts: return .showAlerts
        case .activity: return .showActivity
        case .mirror: return .showMirror
        case .settings: return .showSettings
        }
    }

    init?(shortcut action: ShortcutAction) {
        guard let section = Self.allCases.first(where: { $0.shortcutAction == action }) else { return nil }
        self = section
    }
}

extension ShortcutStore {
    /// The app's store (`UserDefaults.standard`).
    static let shared = ShortcutStore()
}
