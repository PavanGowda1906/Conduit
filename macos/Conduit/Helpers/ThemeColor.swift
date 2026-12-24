import Foundation

/// An sRGB color with components in `0...1`. Pure value type used by the theme engine so that
/// parsing, palette mapping and contrast math stay unit-testable outside SwiftUI.
public struct ThemeRGB: Hashable, Sendable, Codable {
    public var r: Double
    public var g: Double
    public var b: Double

    public init(r: Double, g: Double, b: Double) {
        self.r = Self.clamp(r)
        self.g = Self.clamp(g)
        self.b = Self.clamp(b)
    }

    /// `0xRRGGBB`; any higher bits are ignored.
    public init(rgb24: UInt32) {
        self.init(
            r: Double((rgb24 >> 16) & 0xFF) / 255.0,
            g: Double((rgb24 >> 8) & 0xFF) / 255.0,
            b: Double(rgb24 & 0xFF) / 255.0
        )
    }

    /// Accepts `#rrggbb`, `rrggbb`, `#rgb`, `0xrrggbb`, `#rrggbbaa` (alpha ignored) and the
    /// Xresources form `rgb:rr/gg/bb`. Surrounding quotes and whitespace are ignored.
    public init?(hex text: String) {
        var s = text.trimmingCharacters(in: .whitespacesAndNewlines)
        s = s.trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
        let lower = s.lowercased()
        if lower.hasPrefix("rgb:") {
            let parts = lower.dropFirst(4).split(separator: "/")
            guard parts.count == 3 else { return nil }
            var comps: [Double] = []
            for part in parts {
                guard (1...4).contains(part.count), let v = UInt32(part, radix: 16) else { return nil }
                let maxValue = Double((1 << (4 * part.count)) - 1)
                comps.append(Double(v) / maxValue)
            }
            self.init(r: comps[0], g: comps[1], b: comps[2])
            return
        }
        if lower.hasPrefix("#") {
            s = String(s.dropFirst())
        } else if lower.hasPrefix("0x") {
            s = String(s.dropFirst(2))
        }
        if s.count == 3 {
            s = s.map { "\($0)\($0)" }.joined()
        }
        if s.count == 8 {
            s = String(s.prefix(6))
        }
        guard s.count == 6, s.allSatisfy(\.isHexDigit), let v = UInt32(s, radix: 16) else { return nil }
        self.init(rgb24: v)
    }

    public static let black = ThemeRGB(r: 0, g: 0, b: 0)
    public static let white = ThemeRGB(r: 1, g: 1, b: 1)

    public var rgb24: UInt32 {
        (UInt32((r * 255).rounded()) << 16) | (UInt32((g * 255).rounded()) << 8) | UInt32((b * 255).rounded())
    }

    /// `#RRGGBB`.
    public var hex: String { String(format: "#%06X", rgb24) }

    /// WCAG relative luminance.
    public var luminance: Double {
        0.2126 * Self.linear(r) + 0.7152 * Self.linear(g) + 0.0722 * Self.linear(b)
    }

    /// One sRGB channel to linear light, and back.
    static func linear(_ c: Double) -> Double { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
    static func encoded(_ l: Double) -> Double { l <= 0.0031308 ? l * 12.92 : 1.055 * pow(l, 1 / 2.4) - 0.055 }

    public var isDark: Bool { luminance < 0.18 }

    /// WCAG contrast ratio, `1...21`.
    public func contrast(with other: ThemeRGB) -> Double {
        let a = luminance + 0.05
        let b = other.luminance + 0.05
        return max(a, b) / min(a, b)
    }

    /// Linear sRGB-space mix: `amount = 0` is `self`, `1` is `other`.
    public func mixed(with other: ThemeRGB, _ amount: Double) -> ThemeRGB {
        let t = Self.clamp(amount)
        return ThemeRGB(r: r + (other.r - r) * t, g: g + (other.g - g) * t, b: b + (other.b - b) * t)
    }

    /// HSB with hue, saturation and brightness in `0...1`.
    public var hsb: (hue: Double, saturation: Double, brightness: Double) {
        let maxC = max(r, g, b)
        let minC = min(r, g, b)
        let delta = maxC - minC
        var hue = 0.0
        if delta > 0 {
            if maxC == r {
                hue = ((g - b) / delta).truncatingRemainder(dividingBy: 6)
            } else if maxC == g {
                hue = (b - r) / delta + 2
            } else {
                hue = (r - g) / delta + 4
            }
            hue /= 6
            if hue < 0 { hue += 1 }
        }
        return (hue, maxC > 0 ? delta / maxC : 0, maxC)
    }

    public init(hue: Double, saturation: Double, brightness: Double) {
        let h = (hue.truncatingRemainder(dividingBy: 1) + 1).truncatingRemainder(dividingBy: 1) * 6
        let s = Self.clamp(saturation)
        let v = Self.clamp(brightness)
        let c = v * s
        let x = c * (1 - abs(h.truncatingRemainder(dividingBy: 2) - 1))
        let m = v - c
        let (r1, g1, b1): (Double, Double, Double)
        switch Int(h) {
        case 0: (r1, g1, b1) = (c, x, 0)
        case 1: (r1, g1, b1) = (x, c, 0)
        case 2: (r1, g1, b1) = (0, c, x)
        case 3: (r1, g1, b1) = (0, x, c)
        case 4: (r1, g1, b1) = (x, 0, c)
        default: (r1, g1, b1) = (c, 0, x)
        }
        self.init(r: r1 + m, g: g1 + m, b: b1 + m)
    }

    /// The candidate with the highest contrast against `self`.
    public func bestContrast(among candidates: [ThemeRGB]) -> ThemeRGB {
        candidates.max { contrast(with: $0) < contrast(with: $1) } ?? (isDark ? .white : .black)
    }

    /// Moves `self` toward white or black until it reaches `ratio` against `background`
    /// (or as close as possible), keeping its hue.
    public func ensuringContrast(_ ratio: Double, against background: ThemeRGB) -> ThemeRGB {
        if contrast(with: background) >= ratio { return self }
        let target: ThemeRGB = background.isDark ? .white : .black
        var lo = 0.0
        var hi = 1.0
        for _ in 0..<16 {
            let mid = (lo + hi) / 2
            if mixed(with: target, mid).contrast(with: background) >= ratio { hi = mid } else { lo = mid }
        }
        return mixed(with: target, hi)
    }

    private static func clamp(_ v: Double) -> Double { min(max(v.isFinite ? v : 0, 0), 1) }
}
