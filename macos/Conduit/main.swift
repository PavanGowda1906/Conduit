import AppKit

// Menu-bar agent: no Dock icon (also enforced by LSUIElement in Info.plist).
let app = NSApplication.shared
// Before anything of Conduit exists: a second copy would take the phone's connection from the first.
let second = MainActor.assumeIsolated { SecondCopy() }
let delegate = second == nil ? MainActor.assumeIsolated { AppDelegate() } : nil
if let second { app.delegate = second } else { app.delegate = delegate }
app.setActivationPolicy(.accessory)
app.run()
