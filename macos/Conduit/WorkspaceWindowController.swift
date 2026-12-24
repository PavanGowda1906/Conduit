import AppKit
import SwiftUI

/// The main window: `WorkspaceView` on the last section (`WorkspaceCommands` keeps it, A2).
@MainActor
final class WorkspaceWindowController: ConduitWindowController {
    init(environment: AppEnvironment) {
        super.init(environment: environment, kind: .workspace, title: "Conduit",
                   size: NSSize(width: 1120, height: 740), minSize: NSSize(width: 960, height: 640),
                   autosaveName: "ConduitWorkspaceFrame", display: .shared)
    }

    override func makeContent(minimum: NSSize) -> NSViewController {
        NSHostingController(rootView: WorkspaceView(initialSection: environment.commands.currentSection)
            .frame(minWidth: minimum.width, maxWidth: .infinity, minHeight: minimum.height, maxHeight: .infinity)
            .modifier(PixelWindowRoot(display: display, art: environment.nowPlayingArt))
            .environmentObject(environment))
    }
}
