import AppKit
import ConduitHelpers

/// File panels and questions, on the window they were asked in. With two screens, a dialog of its own opens
/// wherever macOS likes, which can be the other one.
@MainActor
enum Dialogs {
    enum Place {
        /// The window in use.
        case front
        /// The Workspace, also while Settings was the last window in use (a drop from Finder, VoiceOver).
        case workspace
    }

    /// Set at launch.
    static var workspace: () -> NSWindow? = { nil }

    /// The window at `place`, or the sheet that lies on it: a second sheet on the same window would wait for the
    /// first one to close. Nil from the menu bar with no window open, or with it parked by a window manager.
    private static func host(_ place: Place) -> NSWindow? {
        let screens = NSScreen.screens.map(\.visibleFrame)
        // A drop from Finder leaves Finder in front, and Conduit without a main window.
        let candidates = [place == .workspace ? workspace() : nil, NSApp.mainWindow, NSApp.keyWindow].compactMap { $0 }
            + NSApp.orderedWindows
        var window = candidates.first {
            $0.isVisible && !$0.isMiniaturized && $0.canBecomeMain && !$0.isSheet && !($0 is NSPanel)
                && WindowPlacement.isReachable($0.frame, screens: screens)
        }
        while let sheet = window?.attachedSheet { window = sheet }
        return window
    }

    /// Shows an open or save panel; true when the user chose something.
    static func choose(_ panel: NSSavePanel, on place: Place = .front) async -> Bool {
        guard let host = host(place) else {
            activate()
            return await panel.begin() == .OK
        }
        bringForward(host)
        return await panel.beginSheetModal(for: host) == .OK
    }

    /// Asks; ends with `.cancel` when the task is cancelled while the question is on a window.
    static func ask(_ alert: NSAlert, on place: Place = .front) async -> NSApplication.ModalResponse {
        guard let host = host(place) else {
            activate()
            return await alert.runBesideTheRest()
        }
        bringForward(host)
        return await withTaskCancellationHandler {
            await alert.beginSheetModal(for: host)
        } onCancel: {
            Task { @MainActor in host.endSheet(alert.window, returnCode: .cancel) }
        }
    }

    static func activate() {
        if #available(macOS 14.0, *) { NSApp.activate() } else { NSApp.activate(ignoringOtherApps: true) }
    }

    private static func bringForward(_ window: NSWindow) {
        guard !NSApp.isActive else { return }
        activate()
        (window.sheetParent ?? window).makeKeyAndOrderFront(nil)
    }
}

extension NSAlert {
    /// `runModal` inside a Task or a main-queue block holds up everything else on the main actor until it is
    /// answered. From the run loop it does not.
    @MainActor
    func runBesideTheRest() async -> NSApplication.ModalResponse {
        await withCheckedContinuation { answered in
            RunLoop.main.perform { MainActor.assumeIsolated { answered.resume(returning: self.runModal()) } }
        }
    }
}
