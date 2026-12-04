import Combine
import ConduitHelpers
import SwiftUI

/// Lets menu bar shortcuts drive the Workspace: which section is showing, Focus Search, and the
/// Settings shortcut editor's recording state (Carbon hot keys pause while it records).
@MainActor
final class WorkspaceCommands: ObservableObject {
    enum Request: Equatable {
        case focusSearch
    }

    /// Fires when a shortcut asks for a section; `WorkspaceView` then takes `pendingSection`.
    let sectionRequests = PassthroughSubject<Void, Never>()
    /// The section asked for, kept until the Workspace takes it (the window may not exist yet).
    private var pendingSection: WorkspaceView.Section?
    /// The section on screen (written by `WorkspaceView`), so Refresh and Focus Search know where
    /// they act.
    private(set) var currentSection: WorkspaceView.Section = .home
    /// One-shot requests for the visible section.
    let requests = PassthroughSubject<Request, Never>()
    /// The Settings editor is recording a shortcut.
    @Published var isRecordingShortcut = false
    /// Mirror Mode / PC Mode shortcuts macOS refused the last time their scope was active.
    @Published var unavailableHotkeys: Set<ShortcutAction> = []

    func show(_ section: WorkspaceView.Section) {
        pendingSection = section
        sectionRequests.send()
    }

    func takePendingSection() -> WorkspaceView.Section? {
        defer { pendingSection = nil }
        return pendingSection
    }

    func sectionDidAppear(_ section: WorkspaceView.Section) {
        currentSection = section
    }
}

extension WorkspaceView.Section {
    /// The App Navigation shortcut that opens this section (⌘1–⌘6 by default).
    var shortcutAction: ShortcutAction {
        switch self {
        case .home: return .showHome
        case .files: return .showFiles
        case .apps: return .showApps
        case .alerts: return .showAlerts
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
