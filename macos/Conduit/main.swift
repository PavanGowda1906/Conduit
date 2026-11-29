import AppKit

// Menu-bar agent: no Dock icon (also enforced by LSUIElement in Info.plist).
let app = NSApplication.shared
let delegate = MainActor.assumeIsolated { AppDelegate() }
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
