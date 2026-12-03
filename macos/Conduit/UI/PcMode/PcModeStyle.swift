import AppKit
import ConduitHelpers
import SwiftUI

/// Stitch's dark monochrome PC Mode tokens (docs/design/dex-stitch). Active circles and pills are
/// crisp white (#F4F4F6) with near-black (#111113) glyphs. Surfaces inside PC Mode panels are flat
/// fills; the only blur is the panel's window-level NSVisualEffectView.
enum PcModeStyle {
    // MARK: Colors

    static let surface = color(0x0C0C0E)
    static let surfaceTaskbar = color(0x141417)
    static let container = color(0x18181B)
    static let containerHigh = color(0x242428)
    static let containerHover = color(0x2E2E34)
    /// Pressed fill: a step darker than hover.
    static let containerPressed = color(0x28282D)
    static let outline = color(0x2F2F35)
    static let outlineTaskbar = color(0x2A2A30)
    static let onSurface = color(0xF4F4F6)
    static let onSurfaceVariant = color(0x9A9AA3)
    static let active = color(0xF4F4F6)
    static let onActive = color(0x111113)

    static var nsSurfaceTaskbar: NSColor { nsColor(0x141417) }
    static var nsContainer: NSColor { nsColor(0x18181B) }
    static var nsOutline: NSColor { nsColor(0x2F2F35) }
    static var nsOnSurface: NSColor { nsColor(0xF4F4F6) }
    static var nsOnSurfaceVariant: NSColor { nsColor(0x9A9AA3) }

    // MARK: Spacing and radii (points)

    static let spaceXS: CGFloat = 4
    static let spaceSM: CGFloat = 8
    static let spaceTile: CGFloat = 10
    static let spaceMD: CGFloat = 12
    static let spaceLG: CGFloat = 16
    static let spaceXL: CGFloat = 24
    static let taskbarHeight: CGFloat = DesktopDisplayPlanner.taskbarHeight

    static let radiusSM: CGFloat = 8
    static let radiusMD: CGFloat = 12
    static let radiusLG: CGFloat = 16
    static let radiusXL: CGFloat = 24

    /// Popovers float this far above the taskbar strip.
    static let popoverGap: CGFloat = 10

    // MARK: Type (Plus Jakarta Sans; numbers use tabular digits)

    static var titleMd: Font { PixelFonts.uiFont(size: 15, weight: .semibold) }
    static var titleSm: Font { PixelFonts.uiFont(size: 13, weight: .semibold) }
    static var bodyMd: Font { PixelFonts.uiFont(size: 13, weight: .regular) }
    static var labelMd: Font { PixelFonts.uiFont(size: 12, weight: .medium) }
    static var labelSm: Font { PixelFonts.uiFont(size: 11, weight: .medium) }
    static var monoSm: Font { PixelFonts.numericFont(size: 11, weight: .medium) }

    // MARK: Helpers

    private static func color(_ hex: UInt32) -> Color {
        Color(.sRGB, red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255,
              blue: Double(hex & 0xFF) / 255, opacity: 1)
    }

    private static func nsColor(_ hex: UInt32) -> NSColor {
        NSColor(srgbRed: CGFloat((hex >> 16) & 0xFF) / 255, green: CGFloat((hex >> 8) & 0xFF) / 255,
                blue: CGFloat(hex & 0xFF) / 255, alpha: 1)
    }
}

// MARK: - Flat button style

/// Flat tonal button: hover adds a #2E2E34 fill (fast effects), press a darker one. Never scales.
/// `resting` is the fill when idle (clear by default, #F4F4F6 for active controls).
struct PcModeFlatButtonStyle: ButtonStyle {
    var resting: Color = .clear
    /// Off for active (white) controls, which keep their fill.
    var showsHover = true
    var cornerRadius: CGFloat? = nil

    func makeBody(configuration: Configuration) -> some View {
        PcModeFlatButtonBody(configuration: configuration, resting: resting, showsHover: showsHover,
                             cornerRadius: cornerRadius)
    }
}

private struct PcModeFlatButtonBody: View {
    let configuration: ButtonStyleConfiguration
    let resting: Color
    let showsHover: Bool
    let cornerRadius: CGFloat?
    @State private var hovering = false

    var body: some View {
        configuration.label
            .background(shape.fill(fill))
            .contentShape(shape)
            .onHover { hovering = $0 }
            .animation(PixelMotion.fastEffects, value: hovering)
            .animation(PixelMotion.fastEffects, value: configuration.isPressed)
    }

    private var shape: some Shape {
        RoundedRectangle(cornerRadius: cornerRadius ?? 999, style: .continuous)
    }

    private var fill: Color {
        guard showsHover else { return resting }
        if configuration.isPressed { return PcModeStyle.containerPressed }
        return hovering ? PcModeStyle.containerHover : resting
    }
}

// MARK: - Stitch glyphs

/// Draws an SVG-style path given in a `viewBox`-sized coordinate space, scaled into `rect`.
private func scaled(_ rect: CGRect, viewBox: CGSize, _ build: (inout Path) -> Void) -> Path {
    var path = Path()
    build(&path)
    let s = min(rect.width / viewBox.width, rect.height / viewBox.height)
    let dx = rect.minX + (rect.width - viewBox.width * s) / 2
    let dy = rect.minY + (rect.height - viewBox.height * s) / 2
    return path.applying(CGAffineTransform(a: s, b: 0, c: 0, d: s, tx: dx, ty: dy))
}

/// Overview: 8x8 rounded square in a 12x12 box (stroke 1.6).
struct PcModeOverviewGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        scaled(rect, viewBox: CGSize(width: 12, height: 12)) {
            $0.addRoundedRect(in: CGRect(x: 2, y: 2, width: 8, height: 8), cornerSize: CGSize(width: 2, height: 2))
        }
    }
}

/// Home: r=4 circle in a 12x12 box (stroke 1.6).
struct PcModeHomeGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        scaled(rect, viewBox: CGSize(width: 12, height: 12)) {
            $0.addEllipse(in: CGRect(x: 2, y: 2, width: 8, height: 8))
        }
    }
}

/// Back: `M8 2L3.5 6L8 10` chevron in a 12x12 box (stroke 1.6, round caps and joins).
struct PcModeBackGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        scaled(rect, viewBox: CGSize(width: 12, height: 12)) {
            $0.move(to: CGPoint(x: 8, y: 2))
            $0.addLine(to: CGPoint(x: 3.5, y: 6))
            $0.addLine(to: CGPoint(x: 8, y: 10))
        }
    }
}

/// App Drawer: 3x3 dots of r=1.2 in a 14x14 box (filled).
struct PcModeDrawerGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        scaled(rect, viewBox: CGSize(width: 14, height: 14)) { path in
            for x in [2.5, 7, 11.5] {
                for y in [2.5, 7, 11.5] {
                    path.addEllipse(in: CGRect(x: x - 1.2, y: y - 1.2, width: 2.4, height: 2.4))
                }
            }
        }
    }
}

/// The tiling switcher's 14x12 layout pictograms (stroke 1.4).
struct PcModeLayoutGlyph: Shape {
    let layout: TileLayout

    func path(in rect: CGRect) -> Path {
        scaled(rect, viewBox: CGSize(width: 14, height: 12)) { path in
            for (r, radius) in Self.rects(layout) {
                path.addRoundedRect(in: r, cornerSize: CGSize(width: radius, height: radius))
            }
        }
    }

    private static func rects(_ layout: TileLayout) -> [(CGRect, CGFloat)] {
        switch layout {
        case .split50:
            return [(CGRect(x: 1, y: 1, width: 5, height: 10), 1), (CGRect(x: 8, y: 1, width: 5, height: 10), 1)]
        case .split60:
            return [(CGRect(x: 1, y: 1, width: 7, height: 10), 1), (CGRect(x: 10, y: 1, width: 3, height: 10), 1)]
        case .masterStack:
            return [(CGRect(x: 1, y: 1, width: 6, height: 10), 1), (CGRect(x: 9, y: 1, width: 4, height: 4), 1),
                    (CGRect(x: 9, y: 7, width: 4, height: 4), 1)]
        case .grid2x2:
            return [(CGRect(x: 1, y: 1, width: 5, height: 4), 1), (CGRect(x: 8, y: 1, width: 5, height: 4), 1),
                    (CGRect(x: 1, y: 7, width: 5, height: 4), 1), (CGRect(x: 8, y: 7, width: 5, height: 4), 1)]
        case .monocle:
            return [(CGRect(x: 1, y: 1, width: 12, height: 10), 1.5)]
        }
    }
}

extension TileLayout {
    /// Tooltip / accessibility name.
    var title: String {
        switch self {
        case .split50: return "50/50 Split"
        case .split60: return "60/40 Split"
        case .masterStack: return "Master + Stack"
        case .grid2x2: return "2 × 2 Grid"
        case .monocle: return "Monocle"
        }
    }
}
