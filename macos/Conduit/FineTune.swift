import AppKit
import ConduitHelpers

/// FineTune takes the sound of every program and plays it where it decides itself. A call that is to play somewhere else would be silent, so FineTune is told
/// too, in the way it offers to other programs (`finetune://`, `guide/url-schemes.md` in its repository). Only while it runs, and only for Conduit's own sound.
enum FineTune {
    private static var app: NSRunningApplication? { NSRunningApplication.runningApplications(withBundleIdentifier: "com.finetuneapp.FineTune").first }
    static var isRunning: Bool { app != nil }

    @MainActor
    static func play(on device: SoundDevice) {
        guard let app = app?.bundleURL, let own = Bundle.main.bundleIdentifier,
              let url = device.fineTune(app: own) else { return }
        let quietly = NSWorkspace.OpenConfiguration()
        quietly.activates = false
        quietly.addsToRecentItems = false
        NSWorkspace.shared.open([url], withApplicationAt: app, configuration: quietly)
    }
}
