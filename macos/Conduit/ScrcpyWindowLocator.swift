import AppKit
import ConduitHelpers
import ConduitScrcpy

/// Finds scrcpy's video window with `CGWindowListCopyWindowInfo`, off the main actor. Reads only
/// window ids, owners, layers, bounds and on-screen state; never `kCGWindowName`, which would need
/// Screen Recording permission.
enum ScrcpyWindowLocator {
    static func locate(pid: pid_t) async -> ScrcpyWindowCandidate? {
        await Task.detached(priority: .userInitiated) {
            guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
                as? [[String: Any]] else { return nil }
            let candidates = list.compactMap(candidate(from:))
            return ScrcpyWindowPick.pick(candidates, pid: pid)
        }.value
    }

    /// Where its window is, for the one that takes its place.
    @MainActor
    static func place(pid: pid_t, borderless: Bool = false) async -> ScrcpyWindowPlace? {
        // The window list counts from the top-left corner of the first screen, like scrcpy.
        guard let window = await locate(pid: pid), let first = NSScreen.screens.first else { return nil }
        let screens = NSScreen.screens.map {
            CGRect(x: $0.frame.minX, y: first.frame.maxY - $0.frame.maxY, width: $0.frame.width, height: $0.frame.height)
        }
        let titled: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let titleBar = borderless ? 0 : NSWindow.frameRect(forContentRect: .zero, styleMask: titled).height
        return ScrcpyWindowPlace(bounds: window.bounds, screens: screens, titleBar: titleBar)
    }

    /// The window's frame in AppKit coordinates (origin at the bottom-left of the primary screen).
    @MainActor
    static func appKitFrame(of window: ScrcpyWindowCandidate) -> CGRect? {
        guard let primary = NSScreen.screens.first else { return nil }
        return TaskbarPlacement.appKitRect(fromCG: window.bounds, primaryScreenHeight: primary.frame.height)
    }

    private static func candidate(from info: [String: Any]) -> ScrcpyWindowCandidate? {
        guard let number = info[kCGWindowNumber as String] as? NSNumber,
              let owner = info[kCGWindowOwnerPID as String] as? NSNumber,
              let layer = info[kCGWindowLayer as String] as? NSNumber,
              let boundsDict = info[kCGWindowBounds as String] as? NSDictionary,
              let bounds = CGRect(dictionaryRepresentation: boundsDict as CFDictionary) else { return nil }
        let onScreen = (info[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue ?? false
        return ScrcpyWindowCandidate(windowID: number.uint32Value, ownerPID: owner.int32Value, layer: layer.intValue,
                                     bounds: bounds, isOnScreen: onScreen)
    }
}
