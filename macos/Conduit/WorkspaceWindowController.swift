import AppKit
import SwiftUI

/// Hosts `WorkspaceView` inside a seamless PixelOS `NSWindow` with dynamic Dock activation policy:
/// opening the window switches to `.regular` (appears in Dock and ⌘Tab), and closing returns
/// cleanly to `.accessory` (menu-bar-only mode while background services stay alive).
@MainActor
final class WorkspaceWindowController: NSWindowController, NSWindowDelegate {
    private let environment: AppEnvironment

    init(environment: AppEnvironment) {
        self.environment = environment
        PixelFonts.registerIfNeeded()

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1120, height: 740),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Conduit"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 960, height: 640)
        window.setFrameAutosaveName("ConduitWorkspaceFrame")
        window.isReleasedWhenClosed = false
        window.isMovableByWindowBackground = false
        window.appearance = environment.theme.nsAppearance
        window.backgroundColor = environment.theme.currentAppKitPalette.nsSurface

        let rootView = WorkspaceView().environmentObject(environment)
        window.contentViewController = NSHostingController(rootView: rootView)
        window.center()

        super.init(window: window)
        window.delegate = self
        // Follows this window's screen refresh rate and visibility (pauses continuous animation
        // when the Workspace closes to menu-bar mode).
        DisplayRefreshObserver.shared.attach(to: window)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    func show() {
        window?.appearance = environment.theme.nsAppearance
        window?.backgroundColor = environment.theme.currentAppKitPalette.nsSurface
        NSApp.setActivationPolicy(.regular)
        showWindow(nil)
        window?.makeKeyAndOrderFront(nil)
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
        DisplayRefreshObserver.shared.windowDidShow()
    }

    func windowWillClose(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
    }
}
