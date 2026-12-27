import AppKit
import ConduitHelpers
import SwiftUI

/// Shared by Conduit's own windows (Workspace and Settings).
///
/// While at least one is open the app is `.regular` (Dock icon, ⌘Tab, menus); closing the last one
/// returns it to `.accessory` (menu-bar-only mode while background services stay alive). A closed
/// window releases its SwiftUI tree and every store subscription it holds (Task 12 / A2).
@MainActor
class ConduitWindowController: NSWindowController, NSWindowDelegate {
    let environment: AppEnvironment
    let kind: OpenWindows.Window
    /// This window's own refresh rate and visibility (continuous animation pauses when hidden).
    let display: DisplayRefreshObserver
    private let minSize: NSSize
    private let autosaveName: String

    init(environment: AppEnvironment, kind: OpenWindows.Window, title: String, size: NSSize, minSize: NSSize,
         autosaveName: String, display: DisplayRefreshObserver) {
        self.environment = environment
        self.kind = kind
        self.display = display
        self.minSize = minSize
        self.autosaveName = autosaveName
        PixelFonts.registerIfNeeded()

        let window = Self.makeWindow(title: title, size: size)
        super.init(window: window)

        applyTheme()
        setContent(in: window)
        window.setContentSize(size)
        window.center()
        // Also restores the saved frame.
        window.setFrameAutosaveName(autosaveName)
        if !WindowPlacement.isReachable(window.frame, screens: NSScreen.screens.map(\.visibleFrame)) { window.center() }
        window.delegate = self
        display.attach(to: window)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    private static func makeWindow(title: String, size: NSSize) -> NSWindow {
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = title
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isReleasedWhenClosed = false
        window.isMovableByWindowBackground = false
        return window
    }

    /// Opens at `frame`, as a new window once it was shown before: a tiling window manager ties a window to a
    /// desktop, also a closed one, and would put it straight back.
    func show(at frame: NSRect) {
        if wasShown, let old = window, !old.styleMask.contains(.fullScreen) {
            willClose()
            old.delegate = nil
            old.setFrameAutosaveName("")
            old.contentViewController = nil
            let new = Self.makeWindow(title: old.title, size: frame.size)
            window = new
            setContent(in: new)
            new.setFrameAutosaveName(autosaveName)
            new.delegate = self
            display.attach(to: new)
            if old.isVisible || old.isMiniaturized {
                // Both have to be there for a moment, or the manager takes the new one for the old.
                old.alphaValue = 0
                old.ignoresMouseEvents = true
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { old.close() }
            }
        }
        window?.setFrame(frame, display: false)
        show()
    }

    private var wasShown = false

    /// A fresh SwiftUI tree, never smaller than `minimum`.
    func makeContent(minimum: NSSize) -> NSViewController {
        fatalError("subclasses build their content")
    }

    /// AppKit sizes a window to its new content. Sized first, the content is laid out once, at the
    /// real size; otherwise the window shrinks to a point and the page rearranges itself on screen.
    private func setContent(in window: NSWindow) {
        // SwiftUI replaces the window's own `minSize` with that of its root view, which starts
        // under the title bar.
        let titleBar = window.frame.height - window.contentLayoutRect.height
        let content = makeContent(minimum: NSSize(width: minSize.width, height: minSize.height - titleBar))
        content.view.frame = NSRect(origin: .zero, size: window.contentRect(forFrameRect: window.frame).size)
        window.contentViewController = content
    }

    /// The window is closing; its view may be released before `onDisappear` runs.
    func willClose() {}

    /// The SwiftUI tree is alive (tests and diagnostics).
    var hasContent: Bool { window?.contentViewController != nil }

    private func applyTheme() {
        window?.appearance = environment.theme.nsAppearance
        window?.backgroundColor = environment.theme.currentAppKitPalette.nsSurface
    }

    func show() {
        guard let window else { return }
        wasShown = true
        if window.contentViewController == nil {
            // Rebuilt after a close released it; keep the frame the user left.
            let frame = window.frame
            setContent(in: window)
            window.setFrame(frame, display: false)
        }
        applyTheme()
        environment.commands.windows.didOpen(kind)
        NSApp.setActivationPolicy(.regular)
        showWindow(nil)
        window.makeKeyAndOrderFront(nil)
        if #available(macOS 14.0, *) {
            NSApp.activate()
        } else {
            NSApp.activate(ignoringOtherApps: true)
        }
        display.windowDidShow()
    }

    func windowDidBecomeKey(_ notification: Notification) {
        environment.commands.windows.didBecomeKey(kind)
    }

    func windowWillClose(_ notification: Notification) {
        environment.commands.windows.didClose(kind)
        if !environment.commands.windows.showsInDock { NSApp.setActivationPolicy(.accessory) }
        willClose()
        // On the next turn, after AppKit has finished closing the window.
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self, let window = self.window, !window.isVisible, !window.isMiniaturized else { return }
                let frame = window.frame
                window.contentViewController = nil
                window.setFrame(frame, display: false)
            }
        }
    }
}
