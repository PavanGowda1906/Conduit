import AppKit
import ConduitHelpers
import SwiftUI

/// Five curated Material You / PixelOS Monet seed presets.
public enum MonetSeedPreset: String, CaseIterable, Identifiable, Sendable {
    case pixelBlue = "pixel_blue"
    case sage = "sage"
    case terracotta = "terracotta"
    case lavender = "lavender"
    case monochrome = "monochrome"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .pixelBlue: return "Pixel Blue"
        case .sage: return "Sage"
        case .terracotta: return "Terracotta"
        case .lavender: return "Lavender"
        case .monochrome: return "Monochrome"
        }
    }

    public var seedHex: String {
        switch self {
        case .pixelBlue: return "#A8C7FA"
        case .sage: return "#9CD699"
        case .terracotta: return "#E5A982"
        case .lavender: return "#D1BCF5"
        case .monochrome: return "#C7C6CB"
        }
    }

    /// Hue in 0...1 and chroma/saturation factor for single-seed tonal derivation.
    var seedHSB: (hue: Double, saturation: Double) {
        switch self {
        case .pixelBlue: return (217.0 / 360.0, 0.33)
        case .sage: return (117.0 / 360.0, 0.28)
        case .terracotta: return (23.0 / 360.0, 0.43)
        case .lavender: return (262.0 / 360.0, 0.24)
        case .monochrome: return (220.0 / 360.0, 0.02)
        }
    }

    /// Four-quadrant preview swatch tones matching PixelOS Wallpaper & Style circles.
    public var swatchColors: (Color, Color, Color, Color) {
        switch self {
        case .pixelBlue:
            return (Color(hex: 0xA8C7FA), Color(hex: 0xD3E2FF), Color(hex: 0x274773), Color(hex: 0x0A315B))
        case .sage:
            return (Color(hex: 0x9CD699), Color(hex: 0xC2ECC0), Color(hex: 0x244F27), Color(hex: 0x123815))
        case .terracotta:
            return (Color(hex: 0xE5A982), Color(hex: 0xFFDCC6), Color(hex: 0x6B3B1E), Color(hex: 0x46220B))
        case .lavender:
            return (Color(hex: 0xD1BCF5), Color(hex: 0xECE0FD), Color(hex: 0x49346D), Color(hex: 0x331F54))
        case .monochrome:
            return (Color(hex: 0xC7C6CB), Color(hex: 0xE4E2E7), Color(hex: 0x44464C), Color(hex: 0x2D3036))
        }
    }
}

public enum AppearancePreference: String, CaseIterable, Identifiable, Sendable {
    case light = "light"
    case dark = "dark"
    case system = "system"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .light: return "Light"
        case .dark: return "Dark"
        case .system: return "System"
        }
    }
}

/// Complete single-seed Material 3 Expressive tonal palette for Dark and Light modes.
public struct PixelPalette: Equatable, Sendable {
    public let isDark: Bool
    public let seedHex: String

    // Tonal surfaces
    public let surface: Color
    public let surfaceContainerLowest: Color
    public let surfaceContainerLow: Color
    public let surfaceContainer: Color
    public let surfaceContainerHigh: Color
    public let surfaceContainerHighest: Color

    // Primary & containers
    public let primary: Color
    public let onPrimary: Color
    public let primaryContainer: Color
    public let onPrimaryContainer: Color
    public let secondaryContainer: Color
    public let onSecondaryContainer: Color
    /// The accent for icons, dots and lines on a plain surface: the light theme's `primaryContainer`
    /// is a pale fill and can hardly be seen there.
    public var accent: Color { isDark ? primaryContainer : primary }
    /// The main button, and whatever is on or chosen. Glass keeps the theme's own: it moves `primary` for text.
    public var strong: PixelStrongFill { ownStrong ?? PixelStrongFill(self) }
    var ownStrong: PixelStrongFill?

    // Text & outlines
    public let onSurface: Color
    public let onSurfaceVariant: Color
    public let outline: Color
    public let outlineVariant: Color

    // Semantic error
    public let error: Color
    public let errorContainer: Color
    public let onErrorContainer: Color

    /// Not a colour: carried here so that every view which draws text notices a new face.
    var typeface: InterfaceFont = .expressive

    func typeface(_ font: InterfaceFont) -> PixelPalette {
        var p = self
        p.typeface = font
        return p
    }

    public static let pixelBlueDark = PixelPalette.forPreset(.pixelBlue, isDark: true)

    public static func forPreset(_ preset: MonetSeedPreset, isDark: Bool) -> PixelPalette {
        if preset == .pixelBlue && isDark {
            return PixelPalette(
                isDark: true,
                seedHex: "#A8C7FA",
                surface: Color(hex: 0x111318),
                surfaceContainerLowest: Color(hex: 0x0C0E13),
                surfaceContainerLow: Color(hex: 0x191C20),
                surfaceContainer: Color(hex: 0x1E2025),
                surfaceContainerHigh: Color(hex: 0x23262C),
                surfaceContainerHighest: Color(hex: 0x2D3037),
                primary: Color(hex: 0xD3E2FF),
                onPrimary: Color(hex: 0x0A315B),
                primaryContainer: Color(hex: 0xA8C7FA),
                onPrimaryContainer: Color(hex: 0x062E6F),
                secondaryContainer: Color(hex: 0x464951),
                onSecondaryContainer: Color(hex: 0xD8DAE3),
                onSurface: Color(hex: 0xE2E2E9),
                onSurfaceVariant: Color(hex: 0xC3C6D0),
                outline: Color(hex: 0x8D9199),
                outlineVariant: Color(hex: 0x43474F),
                error: Color(hex: 0xFFB4AB),
                errorContainer: Color(hex: 0x93000A),
                onErrorContainer: Color(hex: 0xFFDAD6)
            )
        }
        let hsb = preset.seedHSB
        return derive(hue: hsb.hue, saturation: hsb.saturation, seedHex: preset.seedHex, isDark: isDark)
    }

    /// Generates a coherent single-seed M3 tonal scale from one hue + muted saturation.
    public static func derive(hue: Double, saturation: Double, seedHex: String? = nil, isDark: Bool) -> PixelPalette {
        let h = hue.truncatingRemainder(dividingBy: 1.0)
        let normH = h < 0 ? h + 1.0 : h
        let s = min(max(saturation, 0.0), 0.55)
        let neutralSat = min(s * 0.28, 0.14)

        if isDark {
            let primaryContainer = Color(hsbHue: normH, saturation: s, brightness: 0.96)
            let onPrimaryContainer = Color(hsbHue: normH, saturation: min(s * 1.9, 0.92), brightness: 0.32)
            let primary = Color(hsbHue: normH, saturation: max(s * 0.55, 0.02), brightness: 0.99)
            let onPrimary = Color(hsbHue: normH, saturation: min(s * 1.8, 0.88), brightness: 0.28)
            let hex = seedHex ?? primaryContainer.hexString
            return PixelPalette(
                isDark: true,
                seedHex: hex,
                surface: Color(hsbHue: normH, saturation: neutralSat * 1.1, brightness: 0.095),
                surfaceContainerLowest: Color(hsbHue: normH, saturation: neutralSat * 1.2, brightness: 0.072),
                surfaceContainerLow: Color(hsbHue: normH, saturation: neutralSat * 1.0, brightness: 0.125),
                surfaceContainer: Color(hsbHue: normH, saturation: neutralSat * 0.95, brightness: 0.145),
                surfaceContainerHigh: Color(hsbHue: normH, saturation: neutralSat * 0.9, brightness: 0.172),
                surfaceContainerHighest: Color(hsbHue: normH, saturation: neutralSat * 0.85, brightness: 0.215),
                primary: primary,
                onPrimary: onPrimary,
                primaryContainer: primaryContainer,
                onPrimaryContainer: onPrimaryContainer,
                secondaryContainer: Color(hsbHue: normH, saturation: neutralSat * 0.8, brightness: 0.30),
                onSecondaryContainer: Color(hsbHue: normH, saturation: neutralSat * 0.4, brightness: 0.86),
                onSurface: Color(hsbHue: normH, saturation: neutralSat * 0.35, brightness: 0.91),
                onSurfaceVariant: Color(hsbHue: normH, saturation: neutralSat * 0.45, brightness: 0.78),
                outline: Color(hsbHue: normH, saturation: neutralSat * 0.4, brightness: 0.58),
                outlineVariant: Color(hsbHue: normH, saturation: neutralSat * 0.6, brightness: 0.31),
                error: Color(hex: 0xFFB4AB),
                errorContainer: Color(hex: 0x93000A),
                onErrorContainer: Color(hex: 0xFFDAD6)
            )
        } else {
            let lightSat = min(s * 0.85, 0.48)
            let primaryContainer = Color(hsbHue: normH, saturation: max(lightSat * 0.52, 0.02), brightness: 0.96)
            let onPrimaryContainer = Color(hsbHue: normH, saturation: min(lightSat * 1.85, 0.90), brightness: 0.24)
            // The same brightness is lighter in green and grey than in blue.
            let primary = Color(ThemeRGB(hue: normH, saturation: min(lightSat * 1.65, 0.78), brightness: 0.58).underWhite)
            let onPrimary = Color.white
            let hex = seedHex ?? primaryContainer.hexString
            return PixelPalette(
                isDark: false,
                seedHex: hex,
                surface: Color(hsbHue: normH, saturation: neutralSat * 0.35, brightness: 0.975),
                surfaceContainerLowest: Color.white,
                surfaceContainerLow: Color(hsbHue: normH, saturation: neutralSat * 0.42, brightness: 0.945),
                surfaceContainer: Color(hsbHue: normH, saturation: neutralSat * 0.48, brightness: 0.922),
                surfaceContainerHigh: Color(hsbHue: normH, saturation: neutralSat * 0.54, brightness: 0.896),
                surfaceContainerHighest: Color(hsbHue: normH, saturation: neutralSat * 0.58, brightness: 0.865),
                primary: primary,
                onPrimary: onPrimary,
                primaryContainer: primaryContainer,
                onPrimaryContainer: onPrimaryContainer,
                secondaryContainer: Color(hsbHue: normH, saturation: neutralSat * 0.65, brightness: 0.84),
                onSecondaryContainer: Color(hsbHue: normH, saturation: neutralSat * 0.7, brightness: 0.19),
                onSurface: Color(hsbHue: normH, saturation: neutralSat * 0.6, brightness: 0.13),
                onSurfaceVariant: Color(hsbHue: normH, saturation: neutralSat * 0.55, brightness: 0.32),
                outline: Color(hsbHue: normH, saturation: neutralSat * 0.4, brightness: 0.49),
                outlineVariant: Color(hsbHue: normH, saturation: neutralSat * 0.45, brightness: 0.78),
                error: Color(hex: 0xBA1A1A),
                errorContainer: Color(hex: 0xFFDAD6),
                onErrorContainer: Color(hex: 0x410002)
            )
        }
    }

    // MARK: AppKit NSColor helpers for floating NSPanels

    public var nsSurface: NSColor { NSColor(surface) }
    public var nsSurfaceContainerLow: NSColor { NSColor(surfaceContainerLow) }
    public var nsSurfaceContainer: NSColor { NSColor(surfaceContainer) }
    public var nsSurfaceContainerHigh: NSColor { NSColor(surfaceContainerHigh) }
    public var nsSurfaceContainerHighest: NSColor { NSColor(surfaceContainerHighest) }
    public var nsPrimaryContainer: NSColor { NSColor(primaryContainer) }
    public var nsOnPrimaryContainer: NSColor { NSColor(onPrimaryContainer) }
    public var nsOnSurface: NSColor { NSColor(onSurface) }
    public var nsOnSurfaceVariant: NSColor { NSColor(onSurfaceVariant) }
    public var nsOutlineVariant: NSColor { NSColor(outlineVariant) }
}

extension PixelPalette {
    /// Builds the palette from engine roles (terminal themes, phone Material You palettes).
    public init(roles r: ThemeRoles) {
        self.init(
            isDark: r.isDark,
            seedHex: r.seed.hex,
            surface: Color(r.surface),
            surfaceContainerLowest: Color(r.surfaceContainerLowest),
            surfaceContainerLow: Color(r.surfaceContainerLow),
            surfaceContainer: Color(r.surfaceContainer),
            surfaceContainerHigh: Color(r.surfaceContainerHigh),
            surfaceContainerHighest: Color(r.surfaceContainerHighest),
            primary: Color(r.primary),
            onPrimary: Color(r.onPrimary),
            primaryContainer: Color(r.primaryContainer),
            onPrimaryContainer: Color(r.onPrimaryContainer),
            secondaryContainer: Color(r.secondaryContainer),
            onSecondaryContainer: Color(r.onSecondaryContainer),
            onSurface: Color(r.onSurface),
            onSurfaceVariant: Color(r.onSurfaceVariant),
            outline: Color(r.outline),
            outlineVariant: Color(r.outlineVariant),
            error: Color(r.error),
            errorContainer: Color(r.errorContainer),
            onErrorContainer: Color(r.onErrorContainer)
        )
    }
}

// MARK: - SwiftUI Environment Key

private struct PixelPaletteKey: EnvironmentKey {
    static let defaultValue: PixelPalette = .pixelBlueDark
}

extension EnvironmentValues {
    public var pixelPalette: PixelPalette {
        get { self[PixelPaletteKey.self] }
        set { self[PixelPaletteKey.self] = newValue }
    }
}

// MARK: - Color Hex Helpers

extension Color {
    init(_ rgb: ThemeRGB) {
        self.init(.sRGB, red: rgb.r, green: rgb.g, blue: rgb.b, opacity: 1)
    }

    init(hex: UInt32, alpha: Double = 1.0) {
        let r = Double((hex >> 16) & 0xFF) / 255.0
        let g = Double((hex >> 8) & 0xFF) / 255.0
        let b = Double(hex & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: alpha)
    }

    init(hsbHue: Double, saturation: Double, brightness: Double) {
        let ns = NSColor(hue: hsbHue, saturation: saturation, brightness: brightness, alpha: 1.0)
            .usingColorSpace(.sRGB) ?? NSColor.controlAccentColor
        self.init(nsColor: ns)
    }

    var hexString: String {
        let ns = NSColor(self).usingColorSpace(.sRGB) ?? NSColor.white
        let r = Int(round(ns.redComponent * 255.0))
        let g = Int(round(ns.greenComponent * 255.0))
        let b = Int(round(ns.blueComponent * 255.0))
        return String(format: "#%02X%02X%02X", r, g, b)
    }
}

/// A fill that stands out from any surface in both themes, and what is written on it.
public struct PixelStrongFill: Equatable, Sendable {
    public let color: Color
    public let text: Color
    private let darkHover: Color?

    init(_ p: PixelPalette) {
        color = p.accent
        text = p.isDark ? p.onPrimaryContainer : p.onPrimary
        darkHover = p.isDark ? p.primary : nil
    }

    /// Under the pointer: away from the text, so that it gets easier to read rather than harder.
    public var hover: Color { darkHover ?? Color(ThemeRGB(color).mixed(with: ThemeRGB(text).isDark ? .white : .black, 0.14)) }
}
