import CoreGraphics
import Foundation

/// The Material 3 color roles the app paints with, as plain RGB. `PixelPalette` is built from this.
public struct ThemeRoles: Hashable, Sendable {
    public var isDark: Bool
    public var seed: ThemeRGB

    public var surface: ThemeRGB
    public var surfaceContainerLowest: ThemeRGB
    public var surfaceContainerLow: ThemeRGB
    public var surfaceContainer: ThemeRGB
    public var surfaceContainerHigh: ThemeRGB
    public var surfaceContainerHighest: ThemeRGB

    public var primary: ThemeRGB
    public var onPrimary: ThemeRGB
    public var primaryContainer: ThemeRGB
    public var onPrimaryContainer: ThemeRGB
    public var secondaryContainer: ThemeRGB
    public var onSecondaryContainer: ThemeRGB

    public var onSurface: ThemeRGB
    public var onSurfaceVariant: ThemeRGB
    public var outline: ThemeRGB
    public var outlineVariant: ThemeRGB

    public var error: ThemeRGB
    public var errorContainer: ThemeRGB
    public var onErrorContainer: ThemeRGB
}

/// Which ANSI hue becomes the accent (`primaryContainer`) of a terminal theme.
public enum ThemeAccent: String, CaseIterable, Sendable, Codable {
    case auto, red, green, yellow, blue, magenta, cyan

    /// ANSI normal-color index (1…6); `nil` for `.auto`.
    public var ansiIndex: Int? {
        switch self {
        case .auto: return nil
        case .red: return 1
        case .green: return 2
        case .yellow: return 3
        case .blue: return 4
        case .magenta: return 5
        case .cyan: return 6
        }
    }

    public var displayName: String { rawValue == "auto" ? "Auto" : rawValue.capitalized }
}

public enum ThemeRoleMapper {
    // MARK: Terminal themes

    /// Normal or bright variant of ANSI hue `index` (1…6), whichever stands out more on the background.
    public static func accentColor(for theme: TerminalTheme, index: Int) -> ThemeRGB {
        let normal = theme.ansi[index]
        let bright = theme.ansi[index + 8]
        return normal.contrast(with: theme.background) >= bright.contrast(with: theme.background) ? normal : bright
    }

    /// Blue unless it is too dull or too close to the background, then the most vivid readable hue.
    public static func resolvedAccent(for theme: TerminalTheme, choice: ThemeAccent) -> ThemeRGB {
        if let index = choice.ansiIndex { return accentColor(for: theme, index: index) }
        let blue = accentColor(for: theme, index: 4)
        if blue.hsb.saturation >= 0.18 && blue.contrast(with: theme.background) >= 2.2 { return blue }
        let candidates = [4, 5, 6, 2, 3, 1].map { accentColor(for: theme, index: $0) }
        let readable = candidates.filter { $0.contrast(with: theme.background) >= 2.2 }
        return (readable.isEmpty ? candidates : readable).max { $0.hsb.saturation < $1.hsb.saturation } ?? blue
    }

    public static func roles(for theme: TerminalTheme, accent choice: ThemeAccent) -> ThemeRoles {
        let bg = theme.background
        let fg = theme.foreground
        let dark = theme.isDark
        let accent = resolvedAccent(for: theme, choice: choice)

        let primary = (dark ? accent.mixed(with: .white, 0.3) : accent.mixed(with: .black, 0.25))
            .ensuringContrast(3.0, against: bg)
        let red = theme.ansi[1].contrast(with: bg) >= theme.ansi[9].contrast(with: bg) ? theme.ansi[1] : theme.ansi[9]
        let errorContainer = bg.mixed(with: red, dark ? 0.32 : 0.22)

        return ThemeRoles(
            isDark: dark,
            seed: accent,
            surface: bg,
            surfaceContainerLowest: dark ? bg.mixed(with: .black, 0.3) : bg.mixed(with: .white, 0.6),
            surfaceContainerLow: bg.mixed(with: fg, 0.035),
            surfaceContainer: bg.mixed(with: fg, 0.06),
            surfaceContainerHigh: bg.mixed(with: fg, 0.09),
            surfaceContainerHighest: bg.mixed(with: fg, 0.13),
            primary: primary,
            onPrimary: primary.bestContrast(among: [bg, .black, .white]),
            primaryContainer: accent,
            onPrimaryContainer: readableOn(accent, preferring: [bg, bg.mixed(with: .black, 0.5), fg]),
            secondaryContainer: bg.mixed(with: accent, 0.22),
            onSecondaryContainer: fg.ensuringContrast(4.5, against: bg.mixed(with: accent, 0.22)),
            onSurface: fg.ensuringContrast(4.5, against: bg),
            onSurfaceVariant: fg.mixed(with: bg, 0.25).ensuringContrast(3.5, against: bg),
            outline: fg.mixed(with: bg, 0.5),
            outlineVariant: fg.mixed(with: bg, 0.78),
            error: red.ensuringContrast(3.0, against: bg),
            errorContainer: errorContainer,
            onErrorContainer: (dark ? red.mixed(with: .white, 0.55) : red.mixed(with: .black, 0.55))
                .ensuringContrast(4.5, against: errorContainer)
        )
    }

    /// First preferred color that reaches 4.5:1 on `fill`, else the best of the preferred set plus black/white.
    static func readableOn(_ fill: ThemeRGB, preferring preferred: [ThemeRGB]) -> ThemeRGB {
        if let ok = preferred.first(where: { $0.contrast(with: fill) >= 4.5 }) { return ok }
        return fill.bestContrast(among: preferred + [.black, .white])
    }

    // MARK: Phone (Material You system palette)

    /// Index of each tone in a 13-entry palette: 0, 10, 50, 100, 200 … 900, 1000.
    public enum Tone: Int, CaseIterable, Sendable {
        case t0 = 0, t10, t50, t100, t200, t300, t400, t500, t600, t700, t800, t900, t1000
    }

    public struct TonalPalettes: Hashable, Sendable {
        public var accent1: [ThemeRGB]
        public var accent2: [ThemeRGB]
        public var accent3: [ThemeRGB]
        public var neutral1: [ThemeRGB]
        public var neutral2: [ThemeRGB]

        /// `nil` unless every palette has exactly 13 tones.
        public init?(accent1: [UInt32], accent2: [UInt32], accent3: [UInt32], neutral1: [UInt32], neutral2: [UInt32]) {
            let all = [accent1, accent2, accent3, neutral1, neutral2]
            guard all.allSatisfy({ $0.count == Tone.allCases.count }) else { return nil }
            self.accent1 = accent1.map(ThemeRGB.init(rgb24:))
            self.accent2 = accent2.map(ThemeRGB.init(rgb24:))
            self.accent3 = accent3.map(ThemeRGB.init(rgb24:))
            self.neutral1 = neutral1.map(ThemeRGB.init(rgb24:))
            self.neutral2 = neutral2.map(ThemeRGB.init(rgb24:))
        }
    }

    /// Maps Android's system tonal palettes onto the app's roles, mirroring the Material 3
    /// dark / light schemes Android itself derives from them.
    public static func roles(for p: TonalPalettes, isDark: Bool) -> ThemeRoles {
        func a1(_ t: Tone) -> ThemeRGB { p.accent1[t.rawValue] }
        func a2(_ t: Tone) -> ThemeRGB { p.accent2[t.rawValue] }
        func n1(_ t: Tone) -> ThemeRGB { p.neutral1[t.rawValue] }
        func n2(_ t: Tone) -> ThemeRGB { p.neutral2[t.rawValue] }

        if isDark {
            let surface = n1(.t900).mixed(with: n1(.t1000), 0.35)
            return ThemeRoles(
                isDark: true,
                seed: a1(.t500),
                surface: surface,
                surfaceContainerLowest: n1(.t900).mixed(with: n1(.t1000), 0.55),
                surfaceContainerLow: n1(.t900),
                surfaceContainer: n1(.t900).mixed(with: n1(.t800), 0.25),
                surfaceContainerHigh: n1(.t900).mixed(with: n1(.t800), 0.5),
                surfaceContainerHighest: n1(.t800),
                primary: a1(.t100),
                onPrimary: a1(.t800),
                primaryContainer: a1(.t200),
                onPrimaryContainer: a1(.t800).ensuringContrast(4.5, against: a1(.t200)),
                secondaryContainer: a2(.t700),
                onSecondaryContainer: a2(.t100),
                onSurface: n1(.t100),
                onSurfaceVariant: n2(.t200),
                outline: n2(.t400),
                outlineVariant: n2(.t700),
                error: ThemeRGB(rgb24: 0xFFB4AB),
                errorContainer: ThemeRGB(rgb24: 0x93000A),
                onErrorContainer: ThemeRGB(rgb24: 0xFFDAD6)
            )
        }
        return ThemeRoles(
            isDark: false,
            seed: a1(.t500),
            surface: n1(.t10).mixed(with: n1(.t50), 0.5),
            surfaceContainerLowest: n1(.t0),
            surfaceContainerLow: n1(.t50),
            surfaceContainer: n1(.t50).mixed(with: n1(.t100), 0.5),
            surfaceContainerHigh: n1(.t100),
            surfaceContainerHighest: n1(.t100).mixed(with: n1(.t200), 0.4),
            primary: a1(.t600),
            onPrimary: n1(.t0),
            primaryContainer: a1(.t100),
            onPrimaryContainer: a1(.t900),
            secondaryContainer: a2(.t100),
            onSecondaryContainer: a2(.t900),
            onSurface: n1(.t900),
            onSurfaceVariant: n2(.t700),
            outline: n2(.t500),
            outlineVariant: n2(.t200),
            error: ThemeRGB(rgb24: 0xBA1A1A),
            errorContainer: ThemeRGB(rgb24: 0xFFDAD6),
            onErrorContainer: ThemeRGB(rgb24: 0x410002)
        )
    }
}

// MARK: - Image seed extraction (wallpaper, album art)

public enum MonetSeedExtractor {
    public struct Seed: Hashable, Sendable {
        public let hue: Double
        public let saturation: Double

        /// A light preview of the seed (the tone the app uses for `primaryContainer` in dark mode).
        public var preview: ThemeRGB { ThemeRGB(hue: hue, saturation: saturation, brightness: 0.96) }
    }

    /// Downsamples to 16×16 and returns a muted circular-mean hue, weighted toward saturated,
    /// mid-brightness pixels. `nil` for images without enough color (e.g. grayscale).
    public static func seed(from image: CGImage) -> Seed? {
        let size = 16
        var pixels = [UInt8](repeating: 0, count: size * size * 4)
        let drawn: Bool = pixels.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(
                data: raw.baseAddress,
                width: size,
                height: size,
                bitsPerComponent: 8,
                bytesPerRow: size * 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            ctx.interpolationQuality = .low
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: size, height: size))
            return true
        }
        guard drawn else { return nil }
        return seed(rgbaPixels: pixels)
    }

    /// Same as ``seed(from:)`` on raw RGBA8 pixels.
    public static func seed(rgbaPixels pixels: [UInt8]) -> Seed? {
        var sinSum = 0.0
        var cosSum = 0.0
        var weightSum = 0.0
        var satWeightedSum = 0.0

        for idx in stride(from: 0, to: pixels.count - 3, by: 4) {
            let c = ThemeRGB(r: Double(pixels[idx]) / 255, g: Double(pixels[idx + 1]) / 255, b: Double(pixels[idx + 2]) / 255)
            let (hue, sat, val) = c.hsb
            guard sat > 0.14, val > 0.15, val < 0.94 else { continue }
            let rad = hue * 2 * .pi
            let w = sat * (0.5 + 0.5 * val)
            sinSum += sin(rad) * w
            cosSum += cos(rad) * w
            satWeightedSum += sat * w
            weightSum += w
        }
        guard weightSum > 0 else { return nil }
        var meanRad = atan2(sinSum / weightSum, cosSum / weightSum)
        if meanRad < 0 { meanRad += 2 * .pi }
        let mutedSat = min(max((satWeightedSum / weightSum) * 0.58, 0.24), 0.44)
        return Seed(hue: meanRad / (2 * .pi), saturation: mutedSat)
    }
}
