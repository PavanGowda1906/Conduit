import CoreGraphics
import Foundation

// Pure rules of PC Mode's window pictures: how the cards fill the space, which windows can be cut
// out of the display's picture, and where that picture is in scrcpy's window. The Linux app has the
// same rules (`pcmode/model.rs`). No I/O and no AppKit.

public enum WindowCards {
    /// Cards in rows; `sizes` are those of the pictures, by card.
    public struct Layout: Equatable, Sendable {
        public let rows: [[Int]]
        public let sizes: [CGSize]
    }

    /// The number of rows that makes the pictures largest. `aspects` are width / height; `chrome` is
    /// what a card needs above and below its picture, `gap` the space between two pictures.
    public static func rows(aspects: [Double], width: CGFloat, height: CGFloat, gap: CGFloat, chrome: CGFloat,
                            maxHeight: CGFloat) -> Layout {
        let clean = aspects.map { $0.isFinite ? CGFloat(min(max($0, 0.45), 2.2)) : 1 }
        var best: (height: CGFloat, layout: Layout)?
        for count in 1...5 where !clean.isEmpty && count <= clean.count {
            let perRow = (clean.count + count - 1) / count
            let rows = stride(from: 0, to: clean.count, by: perRow).map { Array($0..<min($0 + perRow, clean.count)) }
            let n = CGFloat(rows.count)
            // The height the vertical space allows, then smaller until every row fits.
            var h = min(max((height - gap * (n - 1)) / n - chrome, 48), maxHeight)
            for row in rows {
                let total = row.map { clean[$0] }.reduce(0, +)
                h = min(h, (width - gap * CGFloat(row.count - 1)) / max(total, 0.1))
            }
            h = max(h, 48).rounded(.down)
            if best.map({ h > $0.height }) ?? true {
                best = (h, Layout(rows: rows, sizes: clean.map { CGSize(width: ($0 * h).rounded(), height: h) }))
            }
        }
        return best?.layout ?? Layout(rows: [], sizes: [])
    }

    /// The window's own pixels are (nearly) all visible, so cutting them out of the display's picture
    /// shows this window and not one above it. `windows` are top first.
    public static func isUncovered(_ windows: [PhoneTask], _ index: Int) -> Bool {
        guard windows.indices.contains(index), windows[index].isVisible else { return false }
        let b = windows[index].bounds
        let covered = windows.prefix(index).filter(\.isVisible).reduce(0) { $0 + overlap(b, $1.bounds) }
        return covered * 100 <= b.width * b.height * 3
    }

    private static func overlap(_ a: PixelRect, _ b: PixelRect) -> Int {
        max(0, min(a.right, b.right) - max(a.left, b.left)) * max(0, min(a.bottom, b.bottom) - max(a.top, b.top))
    }

    /// The usual height of a macOS title bar, for a window whose shape does not tell it.
    private static let titleBar: CGFloat = 28

    /// The part of scrcpy's window (same coordinates, y down) that shows the phone's display: without
    /// the title bar and without the black borders of a window the user has resized.
    public static func pictureFrame(window: CGRect, displayWidth: Int, displayHeight: Int, borderless: Bool) -> CGRect? {
        guard displayWidth > 0, displayHeight > 0, window.width > 0, window.height > 0 else { return nil }
        let aspect = CGFloat(displayWidth) / CGFloat(displayHeight)
        var area = window
        if !borderless {
            // An unresized window is the picture plus the title bar, which is not equally high on every macOS.
            let rest = window.height - (window.width / aspect).rounded()
            let bar = (0...44).contains(rest) ? rest : titleBar
            area.origin.y += bar
            area.size.height -= bar
        }
        guard area.height > 0 else { return nil }
        var size = CGSize(width: area.width, height: (area.width / aspect).rounded())
        if size.height > area.height { size = CGSize(width: (area.height * aspect).rounded(), height: area.height) }
        // Up to a point of difference is rounding, not a border.
        if abs(size.height - area.height) <= 1, abs(size.width - area.width) <= 1 { return area }
        return CGRect(x: area.midX - size.width / 2, y: area.midY - size.height / 2, width: size.width, height: size.height)
    }

    /// Where `bounds` (display pixels) is in a picture of the whole display; `nil` when none of it is.
    public static func cut(_ bounds: PixelRect, displayWidth: Int, displayHeight: Int, pictureWidth: Int, pictureHeight: Int) -> CGRect? {
        guard displayWidth > 0, displayHeight > 0 else { return nil }
        let sx = CGFloat(pictureWidth) / CGFloat(displayWidth), sy = CGFloat(pictureHeight) / CGFloat(displayHeight)
        let whole = CGRect(x: 0, y: 0, width: pictureWidth, height: pictureHeight)
        let r = CGRect(x: CGFloat(bounds.left) * sx, y: CGFloat(bounds.top) * sy, width: CGFloat(bounds.width) * sx,
                       height: CGFloat(bounds.height) * sy).intersection(whole)
        return r.isNull || r.width < 1 || r.height < 1 ? nil : r
    }
}

/// The window switcher while its keys are held: which windows, and which one is chosen.
public struct WindowSwitch: Equatable, Sendable {
    /// Last used first.
    public private(set) var ids: [Int]
    public private(set) var selected: Int

    /// Starts at the window behind the focused one, or at the last used one when none has the focus.
    /// `windows` are top first; `focused` may be newer than their order. `nil` without windows.
    public init?(windows: [PhoneTask], focused: Int?, forward: Bool) {
        guard !windows.isEmpty else { return nil }
        ids = windows.map(\.taskId)
        selected = 0
        if let focused, windows.contains(where: { $0.taskId == focused && $0.isVisible }) {
            ids.removeAll { $0 == focused }
            ids.insert(focused, at: 0)
            step(forward: forward)
        } else if !forward {
            selected = ids.count - 1
        }
    }

    public var chosen: Int? { ids.indices.contains(selected) ? ids[selected] : nil }

    public mutating func step(forward: Bool) {
        guard !ids.isEmpty else { return }
        selected = (selected + (forward ? 1 : ids.count - 1)) % ids.count
    }

    public mutating func select(_ id: Int) {
        if let i = ids.firstIndex(of: id) { selected = i }
    }

    /// Windows opened or closed meanwhile. The order stays, so nothing moves under the user's eyes.
    public mutating func update(_ windows: [PhoneTask]) {
        let now = windows.map(\.taskId)
        let kept = chosen
        ids = ids.filter(now.contains) + now.filter { !ids.contains($0) }
        selected = kept.flatMap(ids.firstIndex) ?? max(0, min(selected, ids.count - 1))
    }

    /// The switcher stays open while all modifiers of its shortcut are down. Without any (an F-key) it
    /// cannot be held and switches at once.
    public static func isHeld(_ needed: ShortcutModifiers, now: ShortcutModifiers) -> Bool {
        !needed.isEmpty && now.isSuperset(of: needed)
    }

    /// The direction an arrow key moves the choice in; `nil` for every other key.
    public static func step(forKey code: UInt32) -> Bool? {
        switch code {
        case KeyCode.rightArrow, KeyCode.downArrow: return true
        case KeyCode.leftArrow, KeyCode.upArrow: return false
        default: return nil
        }
    }
}
