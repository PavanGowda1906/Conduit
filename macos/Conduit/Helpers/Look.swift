/// Settings > Look: the app's surfaces, solid or glass. Colours, text and layout are the same in both.
public enum AppLook: String, CaseIterable, Identifiable, Sendable {
    case pixel
    case glass

    public var id: String { rawValue }

    /// Unknown or missing: Pixel.
    public init(saved: String?) {
        self = saved.flatMap(AppLook.init(rawValue:)) ?? .pixel
    }

    public var title: String {
        switch self {
        case .pixel: return "Pixel"
        case .glass: return "Liquid Glass"
        }
    }

    /// The look on screen: Reduce Transparency always gets the solid surfaces.
    public func shown(reduceTransparency: Bool) -> AppLook {
        reduceTransparency ? .pixel : self
    }
}

/// The Glass slider: 0 is Clear, 1 is Tinted.
public enum GlassTint {
    public static let standard = 0.5

    public static func saved(_ value: Double?) -> Double {
        guard let value, value.isFinite else { return standard }
        return min(max(value, 0), 1)
    }
}

/// The colours of a theme that decide how see-through its glass may be.
public struct GlassColors: Hashable, Sendable {
    /// A filled button or banner and the text on it.
    public struct Pair: Hashable, Sendable {
        public var fill: ThemeRGB
        public var text: ThemeRGB

        public init(fill: ThemeRGB, text: ThemeRGB) {
            self.fill = fill
            self.text = text
        }
    }

    public var isDark: Bool
    /// The window.
    public var surface: ThemeRGB
    /// Cards, bars and whatever lies on them.
    public var containers: [ThemeRGB]
    public var onSurface: ThemeRGB
    public var onSurfaceVariant: ThemeRGB
    public var outline: ThemeRGB
    public var primary: ThemeRGB
    public var onPrimary: ThemeRGB
    public var error: ThemeRGB
    public var primaryFill: Pair
    public var errorFill: Pair

    public init(isDark: Bool, surface: ThemeRGB, containers: [ThemeRGB], onSurface: ThemeRGB,
                onSurfaceVariant: ThemeRGB, outline: ThemeRGB, primary: ThemeRGB, onPrimary: ThemeRGB,
                error: ThemeRGB, primaryFill: Pair, errorFill: Pair) {
        self.isDark = isDark
        self.surface = surface
        self.containers = containers
        self.onSurface = onSurface
        self.onSurfaceVariant = onSurfaceVariant
        self.outline = outline
        self.primary = primary
        self.onPrimary = onPrimary
        self.error = error
        self.primaryFill = primaryFill
        self.errorFill = errorFill
    }
}

/// The worst a surface can lie on: how bright (dark theme) or dark (light theme) the system's blur and
/// glass get, whatever is behind them. 0 is black, 1 white.
public struct GlassBackdrop: Hashable, Sendable {
    /// What a window's blur, or a panel's glass, makes of the desktop.
    public struct Limits: Hashable, Sendable {
        let dark: Double
        let light: Double

        func worst(isDark: Bool) -> ThemeRGB {
            let value = isDark ? dark : light
            return ThemeRGB(r: value, g: value, b: value)
        }
    }

    let window: Limits
    /// A bar's glass over the window's own content.
    let floating: Limits

    /// Measured on macOS 27 over pure white and pure black, with some room: the dark blur gives 83 of
    /// 255 at most and the light one 207 at least, a panel's glass 76 and 173, a bar's 128 and 157.
    public static let measured = GlassBackdrop(window: Limits(dark: 0.38, light: 0.63),
                                               floating: Limits(dark: 0.55, light: 0.57))
    /// Never measured (before macOS 26): anything may come through.
    public static let unknown = GlassBackdrop(window: Limits(dark: 1, light: 0), floating: Limits(dark: 1, light: 0))

    public static var system: GlassBackdrop {
        if #available(macOS 26, *) { return .measured }
        return .unknown
    }
}

/// How much of the theme's own colour lies over the glass, for one position of the slider.
///
/// Text keeps 4.5:1 on the worst backdrop. The clear end is as see-through as that allows, so it
/// depends on the theme.
public struct GlassRecipe: Hashable, Sendable {
    /// Text colours for glass: the theme's own, moved towards white or black only where they would
    /// otherwise fall below the wanted contrast.
    public struct Text: Hashable, Sendable {
        public let onSurface: ThemeRGB
        public let onSurfaceVariant: ThemeRGB
        public let outline: ThemeRGB
        public let primary: ThemeRGB
        /// On something filled with `primary`.
        public let onPrimary: ThemeRGB
        public let error: ThemeRGB

        var all: [ThemeRGB] { [onSurface, onSurfaceVariant, outline, primary, error] }
    }

    static let contrast = 4.5
    /// A card's glass may be this much lighter (dark theme) or darker than the window behind it.
    static let glassLift = 0.05
    /// Themes with faint text get clearer text instead of glass more solid than this.
    private static let solidEnough = 0.9

    /// The theme's surface over the blurred desktop.
    public let window: Double
    /// A card on the window.
    public let card: Double
    /// Anything that lies on a card; plain, no glass of its own.
    public let inner: Double
    /// Bars over scrolling content, toasts and pills: anything can be behind these.
    public let floating: Double
    /// Buttons and banners with a colour of their own.
    public let primaryFill: Double
    public let errorFill: Double
    /// The same colour inside the system's glass.
    public let glassColor: Double

    public let pageText: Text
    public let floatingText: Text

    /// `isOverPicture`: Now Playing's ambient picture covers the window, whatever the slider says.
    public init(colors c: GlassColors, tint: Double, isOverPicture: Bool = false, backdrop: GlassBackdrop = .system) {
        let tint = GlassTint.saved(tint)
        /// From the clear end to the tinted one.
        func opacity(_ clear: Double, _ tinted: Double) -> Double { clear + (max(tinted, clear) - clear) * tint }

        /// The clearest text, and the direction in which a backdrop gets worse.
        let extreme: ThemeRGB = c.isDark ? .white : .black
        let desktop = backdrop.window.worst(isDark: c.isDark)
        let content = backdrop.floating.worst(isDark: c.isDark)
        let mainText = [c.onSurface, c.onSurfaceVariant]
        func clearest(_ fills: [ThemeRGB], over backdrop: ThemeRGB) -> Double {
            let own = Self.leastOpacity(of: fills, over: [backdrop], for: mainText)
            guard own > Self.solidEnough else { return own }
            return max(Self.solidEnough, Self.leastOpacity(of: fills, over: [backdrop], for: [extreme]))
        }
        /// What a card lies on, at its worst.
        func behindCards(_ window: Double) -> ThemeRGB {
            desktop.mixed(with: c.surface, window).mixed(with: extreme, Self.glassLift)
        }

        let clearWindow = clearest([c.surface], over: desktop)
        let clearCard = max(clearest(c.containers, over: behindCards(clearWindow)), 0.2)
        let window = opacity(max(clearWindow, 0.15), 0.92)
        let card = opacity(clearCard, 0.85)
        inner = opacity(max(clearCard, 0.46), 0.92)
        let floating = opacity(max(clearest(c.containers, over: content), clearCard), 0.95)
        func accent(_ pair: GlassColors.Pair) -> Double {
            opacity(Self.leastOpacity(of: [pair.fill], over: [content, c.isDark ? .black : .white], for: [pair.text]), 0.96)
        }
        primaryFill = accent(c.primaryFill)
        errorFill = accent(c.errorFill)
        glassColor = 0.6 * tint

        self.window = window
        self.card = card
        self.floating = floating

        // The picture is never brighter (dark theme) or darker than the window at its clear end.
        let textWindow = isOverPicture ? clearWindow : window
        let behind = behindCards(textWindow)
        pageText = Self.text(c, extreme, on: [desktop.mixed(with: c.surface, textWindow)]
            + c.containers.map { behind.mixed(with: $0, card) } + c.containers)
        floatingText = Self.text(c, extreme, on: c.containers.map { content.mixed(with: $0, floating) } + c.containers)
    }

    /// The least opacity of `fills` from which every text keeps its contrast up to solid; 1 if none does.
    private static func leastOpacity(of fills: [ThemeRGB], over backdrops: [ThemeRGB], for texts: [ThemeRGB]) -> Double {
        var least = 1.0
        for step in stride(from: 100, through: 0, by: -1) {
            let opacity = Double(step) / 100
            let isReadable = fills.allSatisfy { fill in
                backdrops.allSatisfy { backdrop in
                    let background = backdrop.mixed(with: fill, opacity)
                    return texts.allSatisfy { $0.contrast(with: background) >= contrast }
                }
            }
            guard isReadable else { break }
            least = opacity
        }
        return least
    }

    private static func text(_ c: GlassColors, _ extreme: ThemeRGB, on backgrounds: [ThemeRGB]) -> Text {
        // Only the background closest to the text matters.
        let hardest = backgrounds.max {
            $0.contrast(with: extreme) > $1.contrast(with: extreme)
        } ?? c.surface
        func readable(_ color: ThemeRGB) -> ThemeRGB {
            guard color.contrast(with: hardest) < contrast else { return color }
            var low = 0.0
            var high = 1.0
            for _ in 0..<12 {
                let middle = (low + high) / 2
                if color.mixed(with: extreme, middle).contrast(with: hardest) >= contrast { high = middle } else { low = middle }
            }
            return color.mixed(with: extreme, high)
        }
        let primary = readable(c.primary)
        let keepsText = primary == c.primary || c.onPrimary.contrast(with: primary) >= contrast
        return Text(onSurface: readable(c.onSurface), onSurfaceVariant: readable(c.onSurfaceVariant),
                    outline: readable(c.outline), primary: primary,
                    onPrimary: keepsText ? c.onPrimary : primary.bestContrast(among: [c.onPrimary, .black, .white]),
                    error: readable(c.error))
    }
}
