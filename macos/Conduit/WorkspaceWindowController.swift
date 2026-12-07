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

        window.contentViewController = Self.makeContent(environment)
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

    /// A fresh SwiftUI tree on the last section (`WorkspaceCommands` keeps it, A2).
    private static func makeContent(_ environment: AppEnvironment) -> NSViewController {
        let rootView = WorkspaceView(initialSection: environment.commands.currentSection).environmentObject(environment)
        return NSHostingController(rootView: rootView)
    }

    /// The SwiftUI tree is alive (tests and diagnostics).
    var hasContent: Bool { window?.contentViewController != nil }

    func show() {
        if let window, window.contentViewController == nil {
            // Rebuilt after a close released it; keep the frame the user left.
            let frame = window.frame
            window.contentViewController = Self.makeContent(environment)
            window.setFrame(frame, display: false)
        }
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
        // A shortcut being recorded ends with the window (its view may be released before
        // onDisappear runs), so the global hot keys never stay paused.
        environment.commands.isRecordingShortcut = false
        // Task 12 / A2: release the SwiftUI tree (and every store subscription it holds) while
        // the Workspace is closed; `show()` rebuilds it on the last section. Done on the next turn,
        // after AppKit has finished closing the window.
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self, let window = self.window, !window.isVisible else { return }
                let frame = window.frame
                window.contentViewController = nil
                window.setFrame(frame, display: false)
            }
        }
    }
}
