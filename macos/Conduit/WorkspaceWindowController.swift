import AppKit
import SwiftUI

/// Hosts `WorkspaceView` inside a unified `NSWindow` with dynamic Dock activation policy:
/// opening the window switches to `.regular` (appears in Dock and ⌘Tab), and closing returns
/// cleanly to `.accessory` (menu-bar-only mode while background services stay alive).
@MainActor
final class WorkspaceWindowController: NSWindowController, NSWindowDelegate {
    private let environment: AppEnvironment

    init(environment: AppEnvironment) {
        self.environment = environment

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1120, height: 740),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "Conduit Workspace"
        window.titleVisibility = .hidden
        window.minSize = NSSize(width: 960, height: 640)
        window.isReleasedWhenClosed = false
        window.toolbarStyle = .unified
        window.titlebarAppearsTransparent = true
        window.appearance = NSAppearance(named: .darkAqua)
        window.backgroundColor = NSColor(srgbRed: 0.086, green: 0.086, blue: 0.094, alpha: 1.0)

        let rootView = WorkspaceView().environmentObject(environment)
        let hostingController = NSHostingController(rootView: rootView)
        hostingController.sizingOptions = []
        window.contentViewController = hostingController
        window.setContentSize(NSSize(width: 1120, height: 740))
        window.center()
        window.setFrameAutosaveName("ConduitWorkspaceFrame")

        super.init(window: window)
        window.delegate = self
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    func show() {
        NSApp.setActivationPolicy(.regular)
        showWindow(nil)
        window?.makeKeyAndOrderFront(nil)
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
    }

    func windowWillClose(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
    }
}
