import CoreGraphics
import Foundation

// Pure PC Mode taskbar state: pinned apps, the merged pinned + running item list, overflow
// fitting, and picking / placing around the scrcpy window. No I/O and no AppKit.

/// Apps pinned to the taskbar, in pin order. Only valid Android package names are kept, each once,
/// at most `maxCount`. Saved in UserDefaults under `defaultsKey` as a JSON array of strings.
public struct PinnedApps: Equatable, Sendable {
    public static let maxCount = 12
    public static let defaultsKey = DefaultsKey.pcModePinnedPackages.rawValue

    public private(set) var packages: [String]

    public init(_ packages: [String] = []) {
        var out: [String] = []
        for p in packages where out.count < Self.maxCount && AndroidName.isValidPackage(p) && !out.contains(p) {
            out.append(p)
        }
        self.packages = out
    }

    public var isFull: Bool { packages.count >= Self.maxCount }

    public func contains(_ package: String) -> Bool { packages.contains(package) }

    /// `true` when `package` is pinned afterwards; `false` for an invalid name or a full list.
    @discardableResult
    public mutating func pin(_ package: String) -> Bool {
        guard AndroidName.isValidPackage(package) else { return false }
        if packages.contains(package) { return true }
        guard !isFull else { return false }
        packages.append(package)
        return true
    }

    public mutating func unpin(_ package: String) {
        packages.removeAll { $0 == package }
    }

    /// Unpins a pinned package, otherwise pins it. Returns whether it is pinned afterwards.
    @discardableResult
    public mutating func toggle(_ package: String) -> Bool {
        if contains(package) {
            unpin(package)
            return false
        }
        return pin(package)
    }

    public func encoded() -> Data {
        (try? JSONEncoder().encode(packages)) ?? Data("[]".utf8)
    }

    /// Entries that are not strings, not valid package names, duplicates, or past the cap are
    /// dropped; anything that is not a JSON array decodes as no pins.
    public static func decode(_ data: Data?) -> PinnedApps {
        guard let data, let list = (try? JSONSerialization.jsonObject(with: data)) as? [Any] else { return PinnedApps() }
        return PinnedApps(list.compactMap { $0 as? String })
    }
}

/// One taskbar app button.
public struct TaskbarItem: Equatable, Sendable, Identifiable {
    public let package: String
    public let isPinned: Bool
    /// This app's windows on the PC Mode display, top first.
    public let taskIds: [Int]
    /// Holds the focused window.
    public let isFocused: Bool
    /// Running, and none of its windows is visible: minimized (from the taskbar or the window's
    /// own caption) or hidden behind the desktop by Home. A click restores it.
    public let isMinimized: Bool

    public init(package: String, isPinned: Bool, taskIds: [Int], isFocused: Bool, isMinimized: Bool = false) {
        self.package = package
        self.isPinned = isPinned
        self.taskIds = taskIds
        self.isFocused = isFocused
        self.isMinimized = isMinimized
    }

    public var id: String { package }
    public var isRunning: Bool { !taskIds.isEmpty }

    /// What a click on the button does (the Linux app's `dock_click`).
    public var click: TaskbarClick {
        guard let top = taskIds.first else { return .launch }
        if taskIds.count > 1 { return .choose }
        return isFocused ? .minimize(top) : .focus(top)
    }
}

public enum TaskbarClick: Equatable, Sendable {
    case launch
    case focus(Int)
    case minimize(Int)
    /// Several windows: the user picks one.
    case choose
}

public enum TaskbarItems {
    /// The window with keyboard focus: the top window, if it is visible and nothing (such as the
    /// desktop after "show desktop") sits above it.
    public static func focusedWindow(in windows: [PhoneTask]) -> PhoneTask? {
        windows.first { $0.isVisible && $0.zOrder == 0 }
    }

    /// Pinned apps in pin order, then running apps that are not pinned, by their oldest window (task ids
    /// grow): a button keeps its place whatever is focused.
    public static func make(pinned: PinnedApps, windows: [PhoneTask]) -> [TaskbarItem] {
        make(pinned: pinned, windows: windows, focusedTaskId: focusedWindow(in: windows)?.taskId)
    }

    /// Same, with the focused window given (the taskbar shows a click's focus before the phone
    /// reports it).
    public static func make(pinned: PinnedApps, windows: [PhoneTask], focusedTaskId: Int?) -> [TaskbarItem] {
        var running: [String: [Int]] = [:]
        var anyVisible: Set<String> = []
        for w in windows {
            let pkg = w.package
            guard !pkg.isEmpty else { continue }
            running[pkg, default: []].append(w.taskId)
            if w.isVisible { anyVisible.insert(pkg) }
        }
        func item(_ pkg: String, pinned: Bool) -> TaskbarItem {
            let ids = running[pkg] ?? []
            return TaskbarItem(package: pkg, isPinned: pinned, taskIds: ids,
                               isFocused: focusedTaskId.map { ids.contains($0) } ?? false,
                               isMinimized: !ids.isEmpty && !anyVisible.contains(pkg))
        }
        var out = pinned.packages.map { item($0, pinned: true) }
        let others = running.filter { !pinned.contains($0.key) }.sorted { ($0.value.min() ?? 0) < ($1.value.min() ?? 0) }
        out += others.map { item($0.key, pinned: false) }
        return out
    }
}

/// How many taskbar buttons fit in a zone without clipping.
public enum TaskbarFit {
    /// All `count` items when they fit in `available` points; otherwise as many as fit next to an
    /// overflow button of `overflowWidth` (which includes its own spacing).
    public static func visibleCount(count: Int, available: CGFloat, itemWidth: CGFloat, spacing: CGFloat,
                                    overflowWidth: CGFloat) -> Int {
        guard count > 0, itemWidth > 0 else { return 0 }
        let all = CGFloat(count) * itemWidth + CGFloat(count - 1) * max(spacing, 0)
        if all <= available { return count }
        let room = available - overflowWidth
        guard room >= itemWidth else { return 0 }
        let fit = Int(((room + max(spacing, 0)) / (itemWidth + max(spacing, 0))).rounded(.down))
        return min(max(fit, 0), count - 1)
    }
}

/// A window from `CGWindowListCopyWindowInfo`, reduced to what PC Mode needs (no window names,
/// which would need Screen Recording permission).
public struct ScrcpyWindowCandidate: Equatable, Sendable {
    public let windowID: UInt32
    public let ownerPID: Int32
    public let layer: Int
    /// CG global coordinates: points, origin at the top-left of the primary screen.
    public let bounds: CGRect
    public let isOnScreen: Bool

    public init(windowID: UInt32, ownerPID: Int32, layer: Int, bounds: CGRect, isOnScreen: Bool) {
        self.windowID = windowID
        self.ownerPID = ownerPID
        self.layer = layer
        self.bounds = bounds
        self.isOnScreen = isOnScreen
    }
}

public enum ScrcpyWindowPick {
    /// The largest on-screen, normal-layer window owned by `pid` (scrcpy's video window).
    public static func pick(_ windows: [ScrcpyWindowCandidate], pid: Int32) -> ScrcpyWindowCandidate? {
        windows
            .filter { $0.ownerPID == pid && $0.layer == 0 && $0.isOnScreen && $0.bounds.width > 0 && $0.bounds.height > 0 }
            .min { a, b in
                let areaA = a.bounds.width * a.bounds.height
                let areaB = b.bounds.width * b.bounds.height
                return areaA != areaB ? areaA > areaB : a.windowID < b.windowID
            }
    }
}

public enum TaskbarPlacement {
    /// CG global rect (top-left origin) to AppKit (bottom-left origin of the primary screen).
    public static func appKitRect(fromCG rect: CGRect, primaryScreenHeight: CGFloat) -> CGRect {
        CGRect(x: rect.minX, y: primaryScreenHeight - rect.maxY, width: rect.width, height: rect.height)
    }

    /// The strip directly under `window` (AppKit coordinates), as wide as the window. When that
    /// would leave `visibleFrame`, the strip moves up to its bottom edge.
    public static func strip(under window: CGRect, height: CGFloat, visibleFrame: CGRect?) -> CGRect {
        var y = window.minY - height
        if let v = visibleFrame, y < v.minY { y = v.minY }
        return CGRect(x: window.minX, y: y, width: window.width, height: height)
    }
}
