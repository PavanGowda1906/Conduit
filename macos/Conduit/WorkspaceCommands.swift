import Combine
import ConduitHelpers
import SwiftUI

/// Lets menu bar shortcuts drive Conduit's windows: which are open, which section is showing, Focus
/// Search, and the Settings shortcut editor's recording state (Carbon hot keys pause while it records).
///
/// Long-lived (owned by `AppEnvironment`): the Workspace's view tree is released when its window
/// closes (Task 12, amendment A2), so the last section, the Apps search and a Focus Search asked
/// for before the view exists are kept here and picked up by the next view.
@MainActor
final class WorkspaceCommands: ObservableObject {
    enum Request: Equatable {
        case focusSearch(OpenWindows.Window)
    }

    /// The Workspace and Settings windows: open ones and the front one.
    var windows = OpenWindows()
    /// Opens the Settings window (set by the app delegate, which owns it).
    var openSettings: () -> Void = {}
    /// What Focus Search and Refresh act on now.
    var target: ViewTarget { ViewTarget(front: keyWindow ?? windows.front, section: currentSection) }
    /// While a sheet is open the sheet is the key window, and its parent is never reported as key.
    private var keyWindow: OpenWindows.Window? {
        var window = NSApp.keyWindow
        while let parent = window?.sheetParent { window = parent }
        return (window?.windowController as? ConduitWindowController)?.kind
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

    // MARK: Command search (⌘K)

    /// A sheet over the Workspace.
    enum Sheet: String, Identifiable {
        case sendToPhone, recentClips, phones
        var id: String { rawValue }
    }

    @Published var isSearchOpen = false
    @Published var sheet: Sheet?
    /// What can be done now, and doing it (set by `CommandCenter`).
    var searchCommands: () -> [SearchCommand] = { [] }
    var run: (SearchCommand.Act) -> Void = { _ in }
    /// Fires when Settings should scroll to a part; a window still building its view takes it on appear.
    let settingsRequests = PassthroughSubject<Void, Never>()
    private var pendingSettingsPart: SettingsPart?

    func showSettings(_ part: SettingsPart) {
        pendingSettingsPart = part
        openSettings()
        settingsRequests.send()
    }

    func takePendingSettingsPart() -> SettingsPart? {
        defer { pendingSettingsPart = nil }
        return pendingSettingsPart
    }

    // MARK: Sections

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
    func requestFocusSearch(in window: OpenWindows.Window) {
        navigation.requestFocusSearch(in: window)
        requests.send(.focusSearch(window))
    }

    func hasPendingFocusSearch(in window: OpenWindows.Window) -> Bool { navigation.pendingFocusSearch == window }

    /// A search field (or Settings' shortcut search) takes a pending ⌘F meant for its window.
    /// True once per request.
    func takePendingFocusSearch(in window: OpenWindows.Window) -> Bool {
        navigation.takeFocusSearch(in: window)
    }
}

extension ShortcutStore {
    /// The app's store (`UserDefaults.standard`).
    static let shared = ShortcutStore()
}
