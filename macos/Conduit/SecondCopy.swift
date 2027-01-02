import AppKit
import ConduitHelpers

/// What a second copy of Conduit does instead of starting (`OneCopy`): it shows the running one, or gives it what was
/// clicked, and quits. It never touches the phone, adb or the Keychain.
@MainActor
final class SecondCopy: NSObject, NSApplicationDelegate {
    private let running: URL
    private var clicked: [URL] = []

    /// Nil when this is the only copy.
    init?(bundleId: String? = Bundle.main.bundleIdentifier) {
        guard let bundleId else { return nil }
        let apps = NSRunningApplication.runningApplications(withBundleIdentifier: bundleId).filter { !$0.isTerminated }
        let me = ProcessInfo.processInfo.processIdentifier
        func copy(_ pid: pid_t) -> OneCopy.Copy? { OneCopy.started(pid).map { .init(pid: pid, startedAt: $0) } }
        guard let mine = copy(me),
              let elder = OneCopy.elder(than: mine, among: apps.compactMap { copy($0.processIdentifier) }),
              let url = apps.first(where: { $0.processIdentifier == elder.pid })?.bundleURL
        else { return nil }
        running = url
    }

    /// Comes before `applicationDidFinishLaunching` when a click on a phone app in the Dock started this copy.
    func application(_ application: NSApplication, open urls: [URL]) { clicked += urls }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let how = NSWorkspace.OpenConfiguration()
        // A phone app's own window comes to the front, not Conduit's.
        how.activates = clicked.isEmpty
        how.addsToRecentItems = false
        let done: @Sendable (NSRunningApplication?, (any Error)?) -> Void = { _, _ in exit(0) }
        if clicked.isEmpty {
            NSWorkspace.shared.openApplication(at: running, configuration: how, completionHandler: done)
        } else {
            NSWorkspace.shared.open(clicked, withApplicationAt: running, configuration: how, completionHandler: done)
        }
        // The running copy may be busy: this one never stays.
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) { exit(0) }
    }
}
