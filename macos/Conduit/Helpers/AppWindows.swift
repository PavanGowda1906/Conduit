import CoreGraphics

public enum WindowPlacement {
    /// Whether at least half of a restored window lies on one screen. A window manager may have
    /// parked it off screen when its place was saved.
    public static func isReachable(_ frame: CGRect, screens: [CGRect]) -> Bool {
        let area = frame.width * frame.height
        guard area > 0 else { return false }
        return screens.contains { screen in
            let shown = frame.intersection(screen)
            return !shown.isNull && shown.width * shown.height >= area / 2
        }
    }

    /// Where a window opens that belongs to another one, like Settings to the Workspace: its own place
    /// while that is on the same screen, else over the other window. Without one (`anchor` nil, or parked
    /// off screen by a window manager) its own place, or the middle of the first screen when it has none.
    public static func opening(_ frame: CGRect, over anchor: CGRect?, screens: [CGRect]) -> CGRect {
        guard let first = screens.first else { return frame }
        let anchor = anchor.flatMap { isReachable($0, screens: screens) ? $0 : nil }
        let home = anchor.map { screen(of: $0, among: screens) ?? first }
        if isReachable(frame, screens: home.map { [$0] } ?? screens) { return frame }
        let place = home ?? first
        let size = CGSize(width: min(frame.width, place.width), height: min(frame.height, place.height))
        let middle = anchor ?? place
        func clamp(_ value: CGFloat, _ low: CGFloat, _ high: CGFloat) -> CGFloat { min(max(value, low), high) }
        return CGRect(x: clamp((middle.midX - size.width / 2).rounded(), place.minX, place.maxX - size.width),
                      y: clamp((middle.midY - size.height / 2).rounded(), place.minY, place.maxY - size.height),
                      width: size.width, height: size.height)
    }

    private static func screen(of frame: CGRect, among screens: [CGRect]) -> CGRect? {
        func shown(_ screen: CGRect) -> CGFloat {
            let part = frame.intersection(screen)
            return part.isNull ? 0 : part.width * part.height
        }
        return screens.max { shown($0) < shown($1) }
    }
}

/// Conduit's own two windows, the Workspace and Settings: which are open and which was used last.
///
/// The Dock icon and the app's menus stay until the last one closes; ⌘F and ⌘R act on the front one.
public struct OpenWindows: Equatable, Sendable {
    public enum Window: CaseIterable, Equatable, Sendable { case workspace, settings }

    /// Open windows, the last used one at the end.
    private var order: [Window] = []

    public init() {}

    public var front: Window? { order.last }
    public var showsInDock: Bool { !order.isEmpty }

    public mutating func didOpen(_ window: Window) {
        order.removeAll { $0 == window }
        order.append(window)
    }

    /// Ignored for a window that is not open: AppKit can still report one as key while it closes.
    public mutating func didBecomeKey(_ window: Window) {
        guard order.contains(window) else { return }
        didOpen(window)
    }

    public mutating func didClose(_ window: Window) {
        order.removeAll { $0 == window }
    }
}

/// The Workspace's sections, in the order of the navigation pill and of ⌘1–⌘6.
public enum WorkspaceSection: String, CaseIterable, Identifiable, Sendable {
    case home = "Home"
    case files = "Files"
    case apps = "Apps"
    case alerts = "Alerts"
    case mirror = "Mirror & Camera"
    case activity = "Activity"

    public var id: String { rawValue }

    public var order: Int { Self.allCases.firstIndex(of: self) ?? 0 }

    /// The App Navigation shortcut that opens this section.
    public var shortcutAction: ShortcutAction {
        switch self {
        case .home: return .showHome
        case .files: return .showFiles
        case .apps: return .showApps
        case .alerts: return .showAlerts
        case .mirror: return .showMirror
        case .activity: return .showActivity
        }
    }

    public init?(shortcut action: ShortcutAction) {
        guard let section = Self.allCases.first(where: { $0.shortcutAction == action }) else { return nil }
        self = section
    }
}

/// What Focus Search and Refresh act on: the front window, or the Workspace when none is open.
public enum ViewTarget: Equatable, Sendable {
    case settings
    case section(WorkspaceSection)

    public init(front: OpenWindows.Window?, section: WorkspaceSection) {
        self = front == .settings ? .settings : .section(section)
    }

    public var hasSearch: Bool {
        switch self {
        case .settings, .section(.apps), .section(.files), .section(.alerts): return true
        case .section: return false
        }
    }
}
