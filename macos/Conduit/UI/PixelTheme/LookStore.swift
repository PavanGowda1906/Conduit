import AppKit
import Combine
import ConduitHelpers
import SwiftUI

/// Settings > Look, live. Apart from `PixelThemeStore`: the slider must not make the theme's
/// listeners (the phone's "Match Mac" colours, every window's background) run on each step.
@MainActor
final class LookStore: ObservableObject {
    static let shared = LookStore()

    private let defaults = UserDefaults.standard

    @Published var look: AppLook {
        didSet { defaults.set(look.rawValue, forKey: DefaultsKey.look.rawValue) }
    }

    /// 0 (Clear) to 1 (Tinted).
    @Published var glassTint: Double {
        didSet { defaults.set(glassTint, forKey: DefaultsKey.lookGlassTint.rawValue) }
    }

    @Published private(set) var reduceTransparency: Bool

    private var observer: NSObjectProtocol?
    private var made: [PixelGlass] = []
    private var madeFor: Double?

    private init() {
        look = AppLook(saved: defaults.string(forKey: DefaultsKey.look.rawValue))
        glassTint = GlassTint.saved(defaults.object(forKey: DefaultsKey.lookGlassTint.rawValue) as? Double)
        reduceTransparency = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
        observer = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                let reduce = NSWorkspace.shared.accessibilityDisplayShouldReduceTransparency
                if reduce != self.reduceTransparency { self.reduceTransparency = reduce }
            }
        }
    }

    /// The glass for a theme; nil while the Pixel surfaces show. `isOverPicture`: the window shows
    /// Now Playing's ambient picture.
    func glass(for theme: PixelPalette, isOverPicture: Bool = false) -> PixelGlass? {
        guard look.shown(reduceTransparency: reduceTransparency) == .glass else { return nil }
        if madeFor != glassTint || made.count > 4 {
            made.removeAll()
            madeFor = glassTint
        }
        if let glass = made.first(where: { $0.theme == theme && $0.isOverPicture == isOverPicture }) { return glass }
        let glass = PixelGlass(theme: theme, tint: glassTint, isOverPicture: isOverPicture)
        made.append(glass)
        return glass
    }

    /// The glass of toasts and other panels, for the theme they show now.
    var panelGlass: PixelGlass? { glass(for: PixelThemeStore.shared.currentAppKitPalette) }

    /// What a panel paints itself again for. Fires before the new value lands, like `objectWillChange`.
    static var panelChanges: AnyPublisher<Void, Never> {
        shared.objectWillChange.merge(with: PixelThemeStore.shared.objectWillChange).eraseToAnyPublisher()
    }

    /// The colours for a toast or panel in the look on screen.
    func panelPalette(_ theme: PixelPalette) -> PixelPalette { glass(for: theme)?.solid ?? theme }
}

/// One theme as glass: how see-through each kind of surface is, and its palettes for that.
struct PixelGlass: Equatable {
    let recipe: GlassRecipe
    let isOverPicture: Bool
    /// The theme itself, for a colour that must not change.
    let theme: PixelPalette
    /// On the window and its cards: see-through containers.
    let page: PixelPalette
    /// On bars over scrolling content.
    let floating: PixelPalette
    /// Solid containers with the text colours for glass: panels, sheets and popovers.
    let solid: PixelPalette

    init(theme: PixelPalette, tint: Double, isOverPicture: Bool) {
        let recipe = GlassRecipe(colors: GlassColors(theme), tint: tint, isOverPicture: isOverPicture)
        self.recipe = recipe
        self.isOverPicture = isOverPicture
        self.theme = theme
        page = theme.glass(recipe.pageText, opacity: recipe.inner)
        floating = theme.glass(recipe.floatingText, opacity: recipe.floating)
        solid = theme.glass(recipe.floatingText, opacity: 1)
    }
}

extension GlassColors {
    init(_ p: PixelPalette) {
        self.init(
            isDark: p.isDark, surface: ThemeRGB(p.surface),
            containers: [p.surfaceContainerLowest, p.surfaceContainerLow, p.surfaceContainer,
                         p.surfaceContainerHigh, p.surfaceContainerHighest].map(ThemeRGB.init),
            onSurface: ThemeRGB(p.onSurface), onSurfaceVariant: ThemeRGB(p.onSurfaceVariant),
            outline: ThemeRGB(p.outline), primary: ThemeRGB(p.primary), onPrimary: ThemeRGB(p.onPrimary),
            error: ThemeRGB(p.error),
            primaryFill: Pair(fill: ThemeRGB(p.primaryContainer), text: ThemeRGB(p.onPrimaryContainer)),
            errorFill: Pair(fill: ThemeRGB(p.errorContainer), text: ThemeRGB(p.onErrorContainer))
        )
    }
}

extension PixelPalette {
    /// `primary` as a hovered button's fill: glass changes only `primary` text.
    func hoverFill(_ glass: PixelGlass?) -> Color { glass?.theme.primary ?? primary }
}

private extension ThemeRGB {
    init(_ color: Color) {
        let c = NSColor(color).usingColorSpace(.sRGB) ?? .black
        self.init(r: c.redComponent, g: c.greenComponent, b: c.blueComponent)
    }
}

private extension PixelPalette {
    /// `surface` stays solid, as `overAmbient` keeps it.
    func glass(_ text: GlassRecipe.Text, opacity: Double) -> PixelPalette {
        PixelPalette(
            isDark: isDark, seedHex: seedHex, surface: surface,
            surfaceContainerLowest: surfaceContainerLowest.opacity(opacity),
            surfaceContainerLow: surfaceContainerLow.opacity(opacity),
            surfaceContainer: surfaceContainer.opacity(opacity),
            surfaceContainerHigh: surfaceContainerHigh.opacity(opacity),
            surfaceContainerHighest: surfaceContainerHighest.opacity(opacity),
            primary: Color(text.primary), onPrimary: Color(text.onPrimary),
            primaryContainer: primaryContainer, onPrimaryContainer: onPrimaryContainer,
            secondaryContainer: secondaryContainer, onSecondaryContainer: onSecondaryContainer,
            onSurface: Color(text.onSurface), onSurfaceVariant: Color(text.onSurfaceVariant),
            outline: Color(text.outline), outlineVariant: outlineVariant,
            error: Color(text.error), errorContainer: errorContainer, onErrorContainer: onErrorContainer
        )
    }
}
