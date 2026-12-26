import ConduitHelpers
import SwiftUI

/// A small sample of what the phone draws as PC Mode's desktop (`DesktopPicture.kt`): three waves on a
/// 1200 x 800 area that covers the view and keeps its shape.
struct WallpaperSwatch: View {
    let wallpaper: PcModeWallpaper

    /// Start height, then two cubic curves: both control points and the end.
    private static let crests: [(CGFloat, [CGFloat], [CGFloat])] = [
        (560, [240, 260, 520, 700, 820, 380], [1120, 60, 1120, 120, 1220, 130]),
        (640, [260, 380, 520, 800, 840, 500], [1160, 200, 1120, 260, 1220, 270]),
        (730, [260, 540, 560, 860, 860, 640], [1160, 420, 1130, 440, 1220, 440]),
    ]
    /// The dark picture, near enough at this size.
    private static let dark: [UInt32] = [0x0C0C0E, 0x18181B, 0x2A2A30, 0x141417, 0x3A3A42]

    var body: some View {
        Canvas { context, size in
            let c = (wallpaper.colors ?? Self.dark).map(Self.color)
            let scale = max(size.width / 1200, size.height / 800)
            context.translateBy(x: (size.width - 1200 * scale) / 2, y: (size.height - 800 * scale) / 2)
            context.scaleBy(x: scale, y: scale)
            context.fill(Path(CGRect(x: 0, y: 0, width: 1200, height: 800)),
                         with: .linearGradient(Gradient(colors: [c[0], c[1]]), startPoint: .zero, endPoint: CGPoint(x: 1200, y: 800)))
            // Each over the box of its wave, from the top left to this corner of it.
            let fills = [(Gradient(stops: [.init(color: c[2], location: 0), .init(color: c[1], location: 0.7),
                                           .init(color: c[4], location: 1)]), 0.6),
                         (Gradient(colors: [c[3], c[2]]), 0.8), (Gradient(colors: [c[3], c[3]]), 1)]
            for (crest, (gradient, down)) in zip(Self.crests, fills) {
                var path = Path()
                path.move(to: CGPoint(x: -20, y: crest.0))
                for v in [crest.1, crest.2] {
                    path.addCurve(to: CGPoint(x: v[4], y: v[5]), control1: CGPoint(x: v[0], y: v[1]), control2: CGPoint(x: v[2], y: v[3]))
                }
                path.addLine(to: CGPoint(x: 1220, y: 820))
                path.addLine(to: CGPoint(x: -20, y: 820))
                path.closeSubpath()
                let top = crest.2[5]
                context.fill(path, with: .linearGradient(gradient, startPoint: CGPoint(x: -20, y: top),
                                                         endPoint: CGPoint(x: 1220, y: top + (820 - top) * down)))
            }
        }
        .accessibilityHidden(true)
    }

    private static func color(_ hex: UInt32) -> Color {
        Color(.sRGB, red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}
