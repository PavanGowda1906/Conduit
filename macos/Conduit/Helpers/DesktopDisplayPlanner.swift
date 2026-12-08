import CoreGraphics
import Foundation

/// One Mac screen, in AppKit coordinates (points, origin at the bottom-left of the primary screen).
public struct DesktopScreenGeometry: Equatable, Sendable {
    public var frame: CGRect
    /// Without the menu bar and Dock.
    public var visibleFrame: CGRect
    /// Pixels per point: 2 on Retina, 1 on most external monitors.
    public var backingScale: CGFloat

    public init(frame: CGRect, visibleFrame: CGRect, backingScale: CGFloat) {
        self.frame = frame
        self.visibleFrame = visibleFrame
        self.backingScale = backingScale
    }
}

/// The screen a PC Mode session runs on: display number, full frame and pixel scale (R-35).
public struct DesktopScreenIdentity: Equatable, Sendable {
    public var id: UInt32?
    public var frame: CGRect
    public var backingScale: CGFloat

    public init(id: UInt32?, frame: CGRect, backingScale: CGFloat) {
        self.id = id
        self.frame = frame
        self.backingScale = backingScale
    }
}

/// The PC Mode virtual display and where its window and taskbar strip go on the Mac.
public struct DesktopDisplayPlan: Equatable, Sendable {
    /// Android virtual display size and density.
    public let width: Int
    public let height: Int
    public let dpi: Int
    /// One Android pixel per Mac pixel (false when scaled to fit or capped by the encoder).
    public let isPixelExact: Bool
    /// scrcpy window content rect for `--window-*`: points, origin at the top-left of the primary screen.
    public let windowX: Int
    public let windowY: Int
    public let windowWidth: Int
    public let windowHeight: Int
    public let borderless: Bool
    /// Strip under the window kept free for the PC Mode taskbar, AppKit coordinates.
    public let taskbarFrame: CGRect
}

public enum DesktopDisplayPlanner {
    /// R-35: after a monitor unplug, rearrange or resolution change the session is kept only when
    /// the screen it started on is still attached with the same frame and scale. The visible
    /// frame (Dock, menu bar) and PC Mode settings edited mid-session are deliberately ignored:
    /// they change the plan a new session would get, not the screen this one is drawn on.
    public static func stillMatches(sessionScreen: DesktopScreenIdentity?, currentScreens: [DesktopScreenIdentity]) -> Bool {
        guard let sessionScreen else { return false }
        return currentScreens.contains(sessionScreen)
    }

    public static let taskbarHeight: CGFloat = 48
    /// Title bar of a `windowed` scrcpy window.
    public static let titleBarHeight: CGFloat = 28
    /// The encoder rejected 3456x2234 but took 3024x1964 and 3840x2160 (G6), so both sides are
    /// rounded down to a multiple of 16.
    public static let alignment = 16
    /// Largest size verified with H.265 on the V2437.
    public static let encoderLimit = (width: 3840, height: 2160)
    public static let minSide = 320
    public static let baseDpi = 160.0

    /// `nil` when the screen is too small for a usable display.
    public static func plan(resolution: PcModeSettings.Resolution = .matchScreen,
                            density: DesktopDensity = .standard,
                            style: DesktopWindowStyle = .fullScreen,
                            screen: DesktopScreenGeometry,
                            primaryScreenHeight: CGFloat,
                            encoderLimit: (width: Int, height: Int) = encoderLimit) -> DesktopDisplayPlan? {
        let visible = screen.visibleFrame
        let scale = max(screen.backingScale, 1)
        let bottom = visible.minY + taskbarHeight
        let top = visible.maxY - (style == .windowed ? titleBarHeight : 0)
        let availW = visible.width
        let availH = top - bottom
        guard availW >= CGFloat(minSide) / 2, availH >= CGFloat(minSide) / 2 else { return nil }

        var pxW: Int
        var pxH: Int
        var dpi: Int?
        // Scale the window to fill the free area instead of showing it pixel-exact.
        var mustFill = false
        switch resolution {
        case .matchScreen:
            pxW = Int((availW * scale).rounded(.down))
            pxH = Int((availH * scale).rounded(.down))
            if pxW > encoderLimit.width || pxH > encoderLimit.height {
                let f = min(Double(encoderLimit.width) / Double(pxW), Double(encoderLimit.height) / Double(pxH))
                pxW = Int(Double(pxW) * f)
                pxH = Int(Double(pxH) * f)
                mustFill = true
            }
            pxW -= pxW % alignment
            pxH -= pxH % alignment
        case .fixed(let w, let h, let d):
            guard PcModeSettings.widthRange.contains(w), PcModeSettings.widthRange.contains(h),
                  PcModeSettings.dpiRange.contains(d) else { return nil }
            pxW = w
            pxH = h
            dpi = d
            mustFill = style == .fullScreen
        }
        guard pxW >= minSide, pxH >= minSide else { return nil }

        // Window size in points: pixel-exact when it fits, otherwise the largest same-aspect fit.
        let exactW = CGFloat(pxW) / scale
        let exactH = CGFloat(pxH) / scale
        var winW: CGFloat
        var winH: CGFloat
        if exactW <= availW && exactH <= availH && !mustFill {
            winW = exactW
            winH = exactH
        } else {
            let s = min(availW / CGFloat(pxW), availH / CGFloat(pxH))
            winW = (CGFloat(pxW) * s).rounded(.down)
            winH = (CGFloat(pxH) * s).rounded(.down)
        }
        winW = winW.rounded(.down)
        winH = winH.rounded(.down)
        let pixelsPerPoint = Double(pxW) / Double(winW)
        let exact = abs(pixelsPerPoint - Double(scale)) < 0.02

        let x = (visible.minX + (availW - winW) / 2).rounded(.down)
        // AppKit y grows upwards; SDL measures from the primary screen's top edge.
        let sdlY = primaryScreenHeight - (bottom + winH)
        let finalDpi = dpi ?? min(max(Int((baseDpi * pixelsPerPoint * density.factor).rounded()), PcModeSettings.dpiRange.lowerBound),
                                  PcModeSettings.dpiRange.upperBound)
        let taskbar = style == .fullScreen
            ? CGRect(x: visible.minX, y: visible.minY, width: visible.width, height: taskbarHeight)
            : CGRect(x: x, y: visible.minY, width: winW, height: taskbarHeight)
        return DesktopDisplayPlan(width: pxW, height: pxH, dpi: finalDpi, isPixelExact: exact,
                                  windowX: Int(x), windowY: Int(sdlY.rounded(.down)),
                                  windowWidth: Int(winW), windowHeight: Int(winH),
                                  borderless: style == .fullScreen, taskbarFrame: taskbar)
    }
}
