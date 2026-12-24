import AppKit
import SwiftUI

/// Settings in its own window: ⌘, , the app menu, and the gear on Home.
@MainActor
final class SettingsWindowController: ConduitWindowController {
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

    /// A shortcut being recorded ends with the window, so the global hot keys never stay paused.
    override func willClose() {
        environment.commands.isRecordingShortcut = false
    }
}
