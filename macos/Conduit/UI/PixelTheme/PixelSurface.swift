import AppKit
import ConduitHelpers
import SwiftUI

/// What a surface lies on. Only the outermost one gets glass; inside it everything is a plain tint.
enum PixelSurfacePlace: Sendable {
    /// The window itself.
    case page
    /// Above scrolling content.
    case floating
    /// On another surface.
    case inside
}

/// A neutral container, or a fill with a colour of its own.
enum PixelSurfaceTone: Sendable {
    case neutral, primary, error
}

private struct PixelGlassKey: EnvironmentKey {
    static let defaultValue: PixelGlass? = nil
}

private struct PixelSurfacePlaceKey: EnvironmentKey {
    static let defaultValue: PixelSurfacePlace = .page
}

extension EnvironmentValues {
    /// Set by a window that shows the Liquid Glass look; nil is the Pixel look.
    var pixelGlass: PixelGlass? {
        get { self[PixelGlassKey.self] }
        set { self[PixelGlassKey.self] = newValue }
    }

    var pixelSurfacePlace: PixelSurfacePlace {
        get { self[PixelSurfacePlaceKey.self] }
        set { self[PixelSurfacePlaceKey.self] = newValue }
    }
}

extension View {
    /// The one way to put a card, bar, button or banner on its surface: `color` in the Pixel look,
    /// glass tinted with it in the Liquid Glass look.
    func pixelSurface<S: Shape>(_ color: Color, in shape: S, tone: PixelSurfaceTone = .neutral,
                                isControl: Bool = false) -> some View {
        environment(\.pixelSurfacePlace, .inside)
            .background { PixelSurfaceFill(color, in: shape, tone: tone, isControl: isControl) }
    }
}

/// `pixelSurface`'s background, for a component that animates its fill.
struct PixelSurfaceFill<S: Shape>: View {
    @Environment(\.pixelGlass) private var glass
    @Environment(\.pixelSurfacePlace) private var place
    private let color: Color
    private let shape: S
    private let tone: PixelSurfaceTone
    private let isControl: Bool

    init(_ color: Color, in shape: S, tone: PixelSurfaceTone = .neutral, isControl: Bool = false) {
        self.color = color
        self.shape = shape
        self.tone = tone
        self.isControl = isControl
    }

    var body: some View {
        if let glass, place != .inside {
            shape.fill(color.opacity(opacity(glass.recipe)))
                .background {
                    GlassLayer(shape: shape, tint: tint(glass), isControl: isControl, isFloating: place == .floating)
                }
        } else {
            shape.fill(color)
        }
    }

    /// The palette's containers are already see-through, by what suits a surface inside a card.
    private func opacity(_ recipe: GlassRecipe) -> Double {
        switch tone {
        case .neutral: return place == .floating ? 1 : recipe.card / recipe.inner
        case .primary: return recipe.primaryFill
        case .error: return recipe.errorFill
        }
    }

    private func tint(_ glass: PixelGlass) -> Color {
        switch tone {
        case .neutral: return glass.theme.surfaceContainerHigh.opacity(glass.recipe.glassColor)
        case .primary, .error: return color.opacity(max(glass.recipe.glassColor, 0.4))
        }
    }
}

/// Glass alone, for something whose parts paint themselves: a group of rows, the player without a
/// picture. Nothing in the Pixel look.
struct PixelGlassBacking<S: Shape>: View {
    @Environment(\.pixelGlass) private var glass
    @Environment(\.pixelSurfacePlace) private var place
    let shape: S

    /// A long list has no glass: it would be one effect many screens tall.
    private static var tallest: CGFloat { 2400 }

    var body: some View {
        if let glass, place != .inside {
            GeometryReader { proxy in
                if proxy.size.height <= Self.tallest {
                    GlassLayer(shape: shape, tint: glass.theme.surfaceContainerHigh.opacity(glass.recipe.glassColor),
                               isControl: false, isFloating: place == .floating)
                }
            }
        }
    }
}

/// Apple's glass from macOS 26. Before that a card lies on the window's own blur, and only what
/// floats over content blurs that.
private struct GlassLayer<S: Shape>: View {
    let shape: S
    let tint: Color
    let isControl: Bool
    let isFloating: Bool

    var body: some View {
        if #available(macOS 26, *) {
            Color.clear.glassEffect(
                // Interactive glass moves under the pointer.
                .regular.tint(tint).interactive(isControl && !PixelMotion.reduceMotion), in: shape
            )
        } else if isFloating {
            shape.fill(.ultraThinMaterial)
        }
    }
}

/// A window's background as glass: its one blur of what is behind it, under the theme's surface.
struct GlassWindowBackground: View {
    let glass: PixelGlass

    var body: some View {
        ZStack {
            WindowBlur()
            glass.theme.surface.opacity(glass.recipe.window)
        }
        .accessibilityHidden(true)
    }
}

private struct WindowBlur: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .underWindowBackground
        view.blendingMode = .behindWindow
        view.state = .active
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}

/// A sheet or popover: the system draws its window, so its surfaces stay solid. Nothing changes in
/// the Pixel look.
struct SolidInGlass: ViewModifier {
    @Environment(\.pixelGlass) private var glass
    @Environment(\.pixelPalette) private var palette

    func body(content: Content) -> some View {
        content
            .environment(\.pixelPalette, glass?.solid ?? palette)
            .environment(\.pixelGlass, nil)
    }
}
