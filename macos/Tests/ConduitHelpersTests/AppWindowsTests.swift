import Foundation
import Testing
@testable import ConduitHelpers

/// Phase 3a: Settings has its own window, next to the Workspace.
@Suite struct OpenWindowsTests {
    @Test func theDockIconStaysUntilTheLastWindowCloses() {
        for first in OpenWindows.Window.allCases {
            let last: OpenWindows.Window = first == .workspace ? .settings : .workspace
            var windows = OpenWindows()
            #expect(!windows.showsInDock)
            windows.didOpen(.workspace)
            windows.didOpen(.settings)
            windows.didClose(first)
            #expect(windows.showsInDock, "closing \(first) first")
            windows.didClose(last)
            #expect(!windows.showsInDock)
        }
    }

    @Test func oneWindowAloneWorksAsBefore() {
        var windows = OpenWindows()
        windows.didOpen(.settings)
        #expect(windows.showsInDock)
        windows.didOpen(.settings) // ⌘, again only brings it forward
        windows.didClose(.settings)
        #expect(!windows.showsInDock)
    }

    @Test func theFrontWindowIsTheLastOneUsed() {
        var windows = OpenWindows()
        #expect(windows.front == nil)
        windows.didOpen(.workspace)
        windows.didOpen(.settings)
        #expect(windows.front == .settings)
        windows.didBecomeKey(.workspace)
        #expect(windows.front == .workspace)
        windows.didClose(.workspace)
        #expect(windows.front == .settings)
        windows.didClose(.settings)
        #expect(windows.front == nil)
    }

    /// AppKit may still report a window as key while it closes.
    @Test func aClosedWindowDoesNotComeBackByBecomingKey() {
        var windows = OpenWindows()
        windows.didOpen(.settings)
        windows.didClose(.settings)
        windows.didBecomeKey(.settings)
        #expect(windows.front == nil)
        #expect(!windows.showsInDock)
    }
}

@Suite struct WorkspaceSectionTests {
    @Test func thePillHasSixSectionsWithoutSettingsAndActivityLast() {
        #expect(WorkspaceSection.allCases.map(\.rawValue) == ["Home", "Files", "Apps", "Alerts", "Mirror & Camera", "Activity"])
    }

    @Test func theirDefaultKeysRunLeftToRight() {
        let keys = WorkspaceSection.allCases.map { ShortcutDefaults.combo(for: $0.shortcutAction)?.displayString }
        #expect(keys == ["⌘1", "⌘2", "⌘3", "⌘4", "⌘5", "⌘6"])
    }

    @Test func everySectionIsFoundByItsShortcut() {
        for section in WorkspaceSection.allCases {
            #expect(WorkspaceSection(shortcut: section.shortcutAction) == section)
        }
        #expect(WorkspaceSection(shortcut: .openSettings) == nil)
    }

    /// ⌘F and ⌘R act on the window in front.
    @Test func searchAndRefreshFollowTheFrontWindow() {
        #expect(ViewTarget(front: .settings, section: .files) == .settings)
        #expect(ViewTarget(front: .workspace, section: .files) == .section(.files))
        // No window open: the Workspace opens on its last section.
        #expect(ViewTarget(front: nil, section: .apps) == .section(.apps))
        #expect(ViewTarget.settings.hasSearch)
        #expect(ViewTarget.section(.apps).hasSearch)
        #expect(ViewTarget.section(.files).hasSearch)
        #expect(ViewTarget.section(.alerts).hasSearch)
        #expect(!ViewTarget.section(.home).hasSearch)
        #expect(!ViewTarget.section(.activity).hasSearch)
    }
}

@Suite struct WindowPlacementTests {
    private let screen = CGRect(x: 0, y: 0, width: 1470, height: 923)

    /// A tiling window manager parks windows of a hidden workspace just off screen, and AppKit saves that place.
    @Test func aParkedWindowIsNotReachable() {
        #expect(!WindowPlacement.isReachable(CGRect(x: 1469, y: -608, width: 960, height: 640), screens: [screen]))
        #expect(!WindowPlacement.isReachable(CGRect(x: 100, y: 100, width: 960, height: 640), screens: []))
        #expect(!WindowPlacement.isReachable(.zero, screens: [screen]))
    }

    @Test func aWindowTheUserPlacedStaysThere() {
        #expect(WindowPlacement.isReachable(CGRect(x: 235, y: 167, width: 960, height: 640), screens: [screen]))
        #expect(WindowPlacement.isReachable(CGRect(x: 900, y: 0, width: 960, height: 640), screens: [screen]), "partly off the side")
        let second = CGRect(x: 1470, y: 0, width: 1920, height: 1080)
        #expect(WindowPlacement.isReachable(CGRect(x: 1600, y: 200, width: 960, height: 640), screens: [screen, second]))
    }
}

/// Settings belongs to the window its gear is in: on the same screen, not wherever it was closed last.
@Suite struct WindowOpeningTests {
    private let desk = CGRect(x: 0, y: 0, width: 1440, height: 870)
    private let laptop = CGRect(x: 77, y: -832, width: 1280, height: 804)
    private var screens: [CGRect] { [desk, laptop] }

    @Test func settingsFollowsTheWorkspaceToItsScreen() {
        let home = CGRect(x: 90, y: -800, width: 1006, height: 721)
        let far = CGRect(x: 223, y: 80, width: 980, height: 740)
        let placed = WindowPlacement.opening(far, over: home, screens: screens)
        #expect(placed.size == far.size)
        #expect(laptop.contains(placed))
        #expect(abs(placed.midX - home.midX) <= 1)
    }

    @Test func onTheSameScreenItStaysWhereTheUserPutIt() {
        let home = CGRect(x: 10, y: 10, width: 1006, height: 721)
        let mine = CGRect(x: 440, y: 120, width: 980, height: 740)
        #expect(WindowPlacement.opening(mine, over: home, screens: screens) == mine)
    }

    /// A window manager parks the windows of a hidden desktop in a corner.
    @Test func aParkedWindowComesBack() {
        let home = CGRect(x: 10, y: 10, width: 1006, height: 721)
        let parked = CGRect(x: 1439, y: -739, width: 980, height: 740)
        let placed = WindowPlacement.opening(parked, over: home, screens: [desk])
        #expect(desk.contains(placed))
    }

    @Test func aWindowLargerThanTheScreenIsMadeToFit() {
        let home = CGRect(x: 90, y: -800, width: 1006, height: 721)
        let huge = CGRect(x: 0, y: 0, width: 1400, height: 860)
        #expect(laptop.contains(WindowPlacement.opening(huge, over: home, screens: screens)))
    }

    /// Opened without the Workspace (⌘, in another app): its own place, or the middle when that is gone.
    @Test func withoutAWorkspaceItKeepsItsPlace() {
        let mine = CGRect(x: 223, y: 80, width: 980, height: 740)
        #expect(WindowPlacement.opening(mine, over: nil, screens: screens) == mine)
        let lost = CGRect(x: 4000, y: 80, width: 980, height: 740)
        #expect(desk.contains(WindowPlacement.opening(lost, over: nil, screens: screens)))
        #expect(WindowPlacement.opening(lost, over: nil, screens: []) == lost)
    }

    /// The Workspace itself is parked: it says nothing about where the user looks.
    @Test func aParkedWorkspaceIsNoAnchor() {
        let mine = CGRect(x: 223, y: 80, width: 980, height: 740)
        let parked = CGRect(x: 1439, y: -739, width: 1006, height: 721)
        #expect(WindowPlacement.opening(mine, over: parked, screens: [desk]) == mine)
    }
}
