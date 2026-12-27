import AppKit
import QuartzCore
import SwiftUI

/// The playing picture's colours behind a whole window, like YouTube's ambient mode. Core Animation
/// cross-fades and slowly drifts one prepared picture, so the app itself draws nothing per frame.
struct AmbientBackground: NSViewRepresentable {
    @Environment(\.pixelMotion) private var motion
    /// nil fades out to the theme's own surface.
    let image: CGImage?

    func makeNSView(context: Context) -> AmbientLayerView { AmbientLayerView() }

    func updateNSView(_ view: AmbientLayerView, context: Context) {
        view.show(image, animated: motion.isWindowVisible)
        view.setDriftAllowed(motion.allowsContinuousAnimation)
    }
}

final class AmbientLayerView: NSView {
    /// Fades the whole backdrop in and out.
    private let stage = CALayer()
    /// Drifts; holds one layer per picture, more only during a cross-fade.
    private let pictures = CALayer()
    private let grain = CALayer()
    private var shown: CGImage?
    /// The picture of the topmost layer, also while it fades out.
    private var newest: CGImage?
    private var driftAllowed = false

    private static let fadeDuration = 1.2

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
        stage.opacity = 0
        stage.addSublayer(pictures)
        grain.backgroundColor = FilmGrain.pattern
        stage.addSublayer(grain)
        layer?.addSublayer(stage)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        stage.frame = bounds
        grain.frame = bounds
        // Not `frame`: the drift animates the transform.
        pictures.bounds = CGRect(origin: .zero, size: bounds.size)
        pictures.position = CGPoint(x: bounds.midX, y: bounds.midY)
        pictures.sublayers?.forEach { $0.frame = pictures.bounds }
        CATransaction.commit()
    }

    /// Every fade starts from what is on screen, so a skip or a pause in mid-fade never jumps.
    func show(_ image: CGImage?, animated: Bool) {
        guard image !== shown else { return }
        shown = image
        guard let image else {
            fade(stage, to: 0, animated: animated) { [weak self] in
                // Artwork is not kept once nothing plays.
                guard let self, self.shown == nil else { return }
                self.pictures.sublayers?.forEach { $0.removeFromSuperlayer() }
                self.newest = nil
                self.updateDrift()
            }
            return
        }
        // The same picture again, in the middle of its fade-out: only the fade turns round.
        if image !== newest || pictures.sublayers?.isEmpty != false {
            newest = image
            let top = CALayer()
            top.contents = image
            top.contentsGravity = .resizeAspectFill
            top.masksToBounds = true
            top.frame = pictures.bounds
            let below = pictures.sublayers ?? []
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            pictures.addSublayer(top)
            CATransaction.commit()
            if !below.isEmpty {
                top.opacity = 0
                fade(top, to: 1, animated: animated) { below.forEach { $0.removeFromSuperlayer() } }
            }
        }
        fade(stage, to: 1, animated: animated) {}
        updateDrift()
    }

    private func fade(_ layer: CALayer, to opacity: Float, animated: Bool, then done: @escaping @MainActor () -> Void) {
        let from = layer.presentation()?.opacity ?? layer.opacity
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        layer.removeAnimation(forKey: "fade")
        layer.opacity = opacity
        guard animated, from != opacity else { return done() }
        CATransaction.setCompletionBlock { MainActor.assumeIsolated { done() } }
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = from
        fade.toValue = opacity
        fade.duration = Self.fadeDuration
        fade.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
        layer.add(fade, forKey: "fade")
    }

    /// Off while the window is hidden and under Reduce Motion.
    func setDriftAllowed(_ allowed: Bool) {
        driftAllowed = allowed
        updateDrift()
    }

    /// A very slow drift, at a low frame rate: it moves about two points a second. It goes on until a
    /// fade-out ends; stopping it earlier would snap the picture back to the middle.
    private func updateDrift() {
        guard driftAllowed, pictures.sublayers?.isEmpty == false else {
            pictures.removeAnimation(forKey: "drift")
            return
        }
        guard pictures.animation(forKey: "drift") == nil else { return }
        let drift = CAKeyframeAnimation(keyPath: "transform")
        func pose(_ scale: CGFloat, _ x: CGFloat, _ y: CGFloat) -> NSValue {
            NSValue(caTransform3D: CATransform3DTranslate(CATransform3DMakeScale(scale, scale, 1), x, y, 0))
        }
        drift.values = [pose(1.0, 0, 0), pose(1.14, 36, -20), pose(1.18, -30, 26), pose(1.0, 0, 0)]
        drift.duration = 75
        drift.calculationMode = .cubic
        drift.repeatCount = .infinity
        drift.isRemovedOnCompletion = false
        drift.preferredFrameRateRange = CAFrameRateRange(minimum: 8, maximum: 20, preferred: 15)
        pictures.add(drift, forKey: "drift")
    }
}

/// A fine, still grain. The soft pictures span only a few of the screen's brightness steps across a
/// whole window, which shows as wide bands without it.
struct FilmGrain: View {
    var body: some View {
        Image(nsImage: Self.tile)
            .resizable(resizingMode: .tile)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }

    @MainActor static let pattern = NSColor(patternImage: tile).cgColor

    @MainActor static let tile: NSImage = {
        let side = 128
        let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side, bitsPerSample: 8,
                                   samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                                   bitmapFormat: [], bytesPerRow: side * 4, bitsPerPixel: 32)
        // Half a point per dot; the same grain every time.
        let image = NSImage(size: NSSize(width: side / 2, height: side / 2))
        guard let rep, let bytes = rep.bitmapData else { return image }
        var seed: UInt32 = 0x9E37_79B9
        for i in 0..<side * side {
            seed ^= seed << 13
            seed ^= seed >> 17
            seed ^= seed << 5
            // Black or white at up to 2 percent, premultiplied.
            let alpha = UInt8(truncatingIfNeeded: (seed >> 8) % 6)
            let value = seed & 1 == 0 ? 0 : alpha
            for c in 0..<3 { bytes[i * 4 + c] = value }
            bytes[i * 4 + 3] = alpha
        }
        rep.size = image.size
        image.addRepresentation(rep)
        return image
    }()
}

extension PixelPalette {
    /// The same palette with see-through containers, so the ambient picture shows softly through the
    /// cards. Tints, not glass: nothing is blurred live. `surface` stays solid for sheets.
    var overAmbient: PixelPalette {
        // In the light theme the containers' own greys would vanish into the backdrop: white shows.
        PixelPalette(
            isDark: isDark, seedHex: seedHex, surface: surface,
            surfaceContainerLowest: isDark ? surfaceContainerLowest.opacity(0.42) : .white.opacity(0.78),
            surfaceContainerLow: isDark ? surfaceContainerLow.opacity(0.46) : .white.opacity(0.64),
            surfaceContainer: isDark ? surfaceContainer.opacity(0.52) : .white.opacity(0.50),
            surfaceContainerHigh: isDark ? surfaceContainerHigh.opacity(0.58) : .white.opacity(0.46),
            surfaceContainerHighest: isDark ? surfaceContainerHighest.opacity(0.70) : surfaceContainerHighest.opacity(0.85),
            primary: primary, onPrimary: onPrimary, primaryContainer: primaryContainer, onPrimaryContainer: onPrimaryContainer,
            secondaryContainer: secondaryContainer, onSecondaryContainer: onSecondaryContainer,
            onSurface: onSurface, onSurfaceVariant: onSurfaceVariant,
            // The faintest text would drop under 4.5:1 on the brighter backdrop.
            outline: onSurfaceVariant.opacity(0.85), outlineVariant: outlineVariant,
            error: error, errorContainer: errorContainer, onErrorContainer: onErrorContainer
        )
    }
}

private struct PixelSolidPaletteKey: EnvironmentKey {
    static let defaultValue: PixelPalette? = nil
}

extension EnvironmentValues {
    /// The palette without the ambient tints, for anything that floats over scrolling content (in the
    /// Liquid Glass look as see-through as text there allows).
    var pixelSolidPalette: PixelPalette? {
        get { self[PixelSolidPaletteKey.self] }
        set { self[PixelSolidPaletteKey.self] = newValue }
    }
}

/// Gives floating bars solid colours while the ambient background is on, and in the Liquid Glass
/// look the glass for anything over scrolling content.
struct SolidSurfaces: ViewModifier {
    @Environment(\.pixelSolidPalette) private var solid
    @Environment(\.pixelPalette) private var palette

    func body(content: Content) -> some View {
        content
            .environment(\.pixelPalette, solid ?? palette)
            .environment(\.pixelSurfacePlace, .floating)
    }
}
