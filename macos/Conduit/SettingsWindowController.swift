import AppKit
import ConduitHelpers
import SwiftUI

/// Settings in its own window: ⌘, , the app menu, and the gear on Home.
@MainActor
final class SettingsWindowController: ConduitWindowController {
    /// The window whose gear opens Settings.
    var workspace: () -> NSWindow? = { nil }

    init(environment: AppEnvironment) {
        super.init(environment: environment, kind: .settings, title: "Conduit Settings",
                   size: NSSize(width: 980, height: 740), minSize: NSSize(width: 900, height: 560),
                   autosaveName: "ConduitSettingsFrame", display: DisplayRefreshObserver())
    }

    override func makeContent(minimum: NSSize) -> NSViewController {
        NSHostingController(rootView: SettingsView()
            .frame(minWidth: minimum.width, maxWidth: .infinity, minHeight: minimum.height, maxHeight: .infinity)
            .modifier(PixelWindowRoot(display: display, art: environment.nowPlayingArt))
            .environmentObject(environment))
    }

    /// On the Workspace's screen, in front of it. In front already, it stays where it is.
    override func show() {
        guard !isPlacing, let window, !window.isKeyWindow || !window.isVisible else { return super.show() }
        let home = workspace().flatMap { $0.isVisible && !$0.isMiniaturized ? $0.frame : nil }
        let frame = WindowPlacement.opening(window.frame, over: home, screens: NSScreen.screens.map(\.visibleFrame))
        // The right place on a desktop that is not shown is the wrong place too.
        guard frame != window.frame || (window.isVisible && !window.isOnActiveSpace) else { return super.show() }
        isPlacing = true
        defer { isPlacing = false }
        show(at: frame)
    }

    private var isPlacing = false

    /// A shortcut being recorded ends with the window, so the global hot keys never stay paused.
    override func willClose() {
        environment.commands.isRecordingShortcut = false
    }
}
