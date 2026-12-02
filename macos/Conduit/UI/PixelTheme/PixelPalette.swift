import AppKit
import CoreGraphics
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

    // Text & outlines
    public let onSurface: Color
    public let onSurfaceVariant: Color
    public let outline: Color
    public let outlineVariant: Color

    // Semantic error
    public let error: Color
    public let errorContainer: Color
    public let onErrorContainer: Color

    public static let pixelBlueDark = PixelPalette.forPreset(.pixelBlue, isDark: true)
    public static let pixelBlueLight = PixelPalette.forPreset(.pixelBlue, isDark: false)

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
            let primary = Color(hsbHue: normH, saturation: min(lightSat * 1.65, 0.78), brightness: 0.58)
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

// MARK: - Live Theme Store

@MainActor
public final class PixelThemeStore: ObservableObject {
    public static let shared = PixelThemeStore()

    private enum Keys {
        static let preset = "pixelMonetPreset"
        static let appearance = "pixelAppearancePreference"
        static let dynamicMedia = "pixelDynamicFromNowPlaying"
    }

    private let defaults = UserDefaults.standard

    @Published public var preset: MonetSeedPreset {
        didSet {
            defaults.set(preset.rawValue, forKey: Keys.preset)
        }
    }

    @Published public var appearance: AppearancePreference {
        didSet {
            defaults.set(appearance.rawValue, forKey: Keys.appearance)
            applyWindowAppearances()
        }
    }

    @Published public var dynamicFromNowPlaying: Bool {
        didSet {
            defaults.set(dynamicFromNowPlaying, forKey: Keys.dynamicMedia)
            if !dynamicFromNowPlaying {
                artworkSeed = nil
                lastArtworkDigest = nil
            }
        }
    }

    @Published private(set) var artworkSeed: (hue: Double, saturation: Double, hex: String)?
    private var lastArtworkDigest: Int?

    public init() {
        let savedPreset = UserDefaults.standard.string(forKey: Keys.preset).flatMap(MonetSeedPreset.init(rawValue:))
        let savedAppearance = UserDefaults.standard.string(forKey: Keys.appearance).flatMap(AppearancePreference.init(rawValue:))
        self.preset = savedPreset ?? .pixelBlue
        self.appearance = savedAppearance ?? .dark
        self.dynamicFromNowPlaying = UserDefaults.standard.bool(forKey: Keys.dynamicMedia)
    }

    public func palette(forSystemColorScheme scheme: ColorScheme) -> PixelPalette {
        let isDark: Bool
        switch appearance {
        case .dark: isDark = true
        case .light: isDark = false
        case .system: isDark = (scheme == .dark)
        }
        if dynamicFromNowPlaying, let seed = artworkSeed {
            return PixelPalette.derive(hue: seed.hue, saturation: seed.saturation, seedHex: seed.hex, isDark: isDark)
        }
        return PixelPalette.forPreset(preset, isDark: isDark)
    }

    /// Current AppKit palette using NSApp effectiveAppearance when set to `.system`.
    public var currentAppKitPalette: PixelPalette {
        let isSystemDark = NSApp?.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        return palette(forSystemColorScheme: isSystemDark ? .dark : .light)
    }

    public var nsAppearance: NSAppearance? {
        switch appearance {
        case .dark: return NSAppearance(named: .darkAqua)
        case .light: return NSAppearance(named: .aqua)
        case .system: return nil
        }
    }

    public func applyWindowAppearances() {
        let target = nsAppearance
        for window in NSApp?.windows ?? [] where !(window is NSPanel) {
            window.appearance = target
            window.backgroundColor = currentAppKitPalette.nsSurface
        }
    }

    /// Updates dynamic seed extraction purely in memory from `MediaInfo`. Never logs or writes to disk.
    public func updateFromMedia(isPlaying: Bool, artworkJpeg: Data?) {
        guard dynamicFromNowPlaying, isPlaying, let data = artworkJpeg, !data.isEmpty else {
            if artworkSeed != nil {
                artworkSeed = nil
                lastArtworkDigest = nil
            }
            return
        }
        let digest = data.hashValue
        guard digest != lastArtworkDigest else { return }
        lastArtworkDigest = digest
        Task.detached(priority: .utility) { [weak self] in
            let extracted = Self.extractMutedSeed(from: data)
            await MainActor.run {
                guard let self, self.dynamicFromNowPlaying, self.lastArtworkDigest == digest else { return }
                self.artworkSeed = extracted
            }
        }
    }

    /// Downsamples JPEG in memory to 16×16 pixels and picks a muted circular-mean Monet hue.
    nonisolated private static func extractMutedSeed(from data: Data) -> (hue: Double, saturation: Double, hex: String)? {
        guard let nsImage = NSImage(data: data),
              let cgImage = nsImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return nil
        }
        let size = 16
        var pixels = [UInt8](repeating: 0, count: size * size * 4)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: &pixels,
            width: size,
            height: size,
            bitsPerComponent: 8,
            bytesPerRow: size * 4,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return nil }
        ctx.interpolationQuality = .low
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: size, height: size))

        var sinSum = 0.0
        var cosSum = 0.0
        var weightSum = 0.0
        var satWeightedSum = 0.0

        for idx in stride(from: 0, to: pixels.count, by: 4) {
            let r = Double(pixels[idx]) / 255.0
            let g = Double(pixels[idx + 1]) / 255.0
            let b = Double(pixels[idx + 2]) / 255.0
            let maxC = max(r, g, b)
            let minC = min(r, g, b)
            let delta = maxC - minC
            let sat = maxC > 0 ? (delta / maxC) : 0
            let val = maxC
            guard sat > 0.14, val > 0.15, val < 0.94 else { continue }

            var hueDeg: Double = 0
            if delta > 0 {
                if maxC == r {
                    hueDeg = 60.0 * (((g - b) / delta).truncatingRemainder(dividingBy: 6.0))
                } else if maxC == g {
                    hueDeg = 60.0 * (((b - r) / delta) + 2.0)
                } else {
                    hueDeg = 60.0 * (((r - g) / delta) + 4.0)
                }
                if hueDeg < 0 { hueDeg += 360.0 }
            }
            let rad = hueDeg * .pi / 180.0
            let w = sat * (0.5 + 0.5 * val)
            sinSum += sin(rad) * w
            cosSum += cos(rad) * w
            satWeightedSum += sat * w
            weightSum += w
        }

        guard weightSum > 0 else { return nil }
        var meanRad = atan2(sinSum / weightSum, cosSum / weightSum)
        if meanRad < 0 { meanRad += 2.0 * .pi }
        let hue = meanRad / (2.0 * .pi)
        let mutedSat = min(max((satWeightedSum / weightSum) * 0.58, 0.24), 0.44)
        let preview = Color(hsbHue: hue, saturation: mutedSat, brightness: 0.96)
        return (hue, mutedSat, preview.hexString)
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
