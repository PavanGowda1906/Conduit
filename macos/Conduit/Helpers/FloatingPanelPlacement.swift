import CoreGraphics
import Foundation

/// Where a user-movable floating panel sits: the centre of its bottom edge (or top edge, when it
/// was dropped in the upper half of a screen) in global screen coordinates. Anchoring an edge
/// lets the panel grow away from the screen edge it was put against when it expands.
public struct PanelAnchor: Equatable, Codable, Sendable {
    public var x: Double
    public var y: Double
    public var fromTop: Bool

    public init(x: Double, y: Double, fromTop: Bool) {
        self.x = x
        self.y = y
        self.fromTop = fromTop
    }

    public var point: CGPoint { CGPoint(x: x, y: y) }
}

/// Pure placement math for the transfer panel (no AppKit), so it can be unit tested.
public enum FloatingPanelPlacement {
    /// Frame for a panel of `size` hanging from `anchor`, kept fully inside `bounds`.
    public static func frame(size: CGSize, anchor: PanelAnchor, in bounds: CGRect) -> CGRect {
        let y = anchor.fromTop ? anchor.y - size.height : anchor.y
        return clamp(CGRect(x: anchor.x - size.width / 2, y: y, width: size.width, height: size.height), to: bounds)
    }

    /// Anchor for a panel the user dropped at `frame` on a screen whose usable area is `bounds`.
    public static func anchor(for frame: CGRect, in bounds: CGRect) -> PanelAnchor {
        let f = clamp(frame, to: bounds)
        let top = f.midY > bounds.midY
        return PanelAnchor(x: f.midX, y: top ? f.maxY : f.minY, fromTop: top)
    }

    /// Moves `frame` (without resizing, unless it is larger than `bounds`) to lie inside `bounds`.
    public static func clamp(_ frame: CGRect, to bounds: CGRect) -> CGRect {
        var f = frame
        f.size.width = min(f.width, bounds.width)
        f.size.height = min(f.height, bounds.height)
        f.origin.x = min(max(f.minX, bounds.minX), bounds.maxX - f.width)
        f.origin.y = min(max(f.minY, bounds.minY), bounds.maxY - f.height)
        return f
    }

    /// Moves `frame` clear of `obstacle` (another floating panel) when they overlap or come within
    /// `gap`: above it when `preferAbove` (a bottom-anchored panel), else below; the other side if
    /// the preferred one does not fit in `bounds`.
    public static func avoiding(
        _ frame: CGRect, obstacle: CGRect?, gap: CGFloat, preferAbove: Bool, in bounds: CGRect
    ) -> CGRect {
        guard let o = obstacle, frame.intersects(o.insetBy(dx: -gap, dy: -gap)) else { return frame }
        var f = frame
        let above = o.maxY + gap
        let below = o.minY - gap - f.height
        let fitsAbove = above + f.height <= bounds.maxY
        let fitsBelow = below >= bounds.minY
        f.origin.y = preferAbove ? (fitsAbove || !fitsBelow ? above : below) : (fitsBelow || !fitsAbove ? below : above)
        return clamp(f, to: bounds)
    }

    /// Whether a saved anchor is still usable: it must lie on one of the current screens.
    public static func isOnScreen(_ anchor: PanelAnchor, screens: [CGRect]) -> Bool {
        screens.contains { $0.insetBy(dx: -1, dy: -1).contains(anchor.point) }
    }
}
