/// Pure picture maths for Now Playing: where the picture sits, how dark the fade under the text must
/// be, and the soft colours behind the whole app. Works on a tiny copy of the picture, in memory only.

/// The sharp picture inside a card. A soft copy fills the rest, so the card has no empty part.
public struct ArtworkPlacement: Equatable, Sendable {
    public enum Edge: Sendable {
        /// Wide card: full height, at the right.
        case trailing
        /// Tall card: full width, at the top.
        case top
    }

    public let width: Double
    public let height: Double
    /// Length of the fade into the soft copy; 0 when the picture fills the card.
    public let fade: Double

    /// The picture may grow past its natural fit by this much, cropping at most a third.
    static let zoom = 1.45

    public init(width cardWidth: Double, height cardHeight: Double, aspect: Double, edge: Edge) {
        let aspect = aspect.isFinite && aspect > 0 ? min(max(aspect, 0.2), 5) : 1
        let along = edge == .trailing ? cardWidth : cardHeight
        let natural = edge == .trailing ? cardHeight * aspect : cardWidth / aspect
        let wanted = natural * Self.zoom
        let length = wanted >= along * 0.96 ? along : wanted
        width = edge == .trailing ? length : cardWidth
        height = edge == .trailing ? cardHeight : length
        fade = length < along ? length * 0.45 : 0
    }

    /// Share of the picture that shows once it fills `width` x `height`.
    func visibleShare(aspect: Double) -> Double {
        guard width > 0, height > 0 else { return 0 }
        let box = width / height
        return min(box, aspect) / max(box, aspect)
    }
}

/// The dark fade under white text.
public enum TextScrim {
    /// Black opacity that keeps white text at 4.5:1 or better over a picture whose brightest parts
    /// have luminance `brightest`.
    public static func opacity(brightest: Double) -> Double {
        // Luminance 0.183 gives 4.5:1 against white; that is sRGB 0.466.
        let value = ThemeRGB.encoded(min(max(brightest, 0), 1))
        let needed = value > 0 ? 1 - 0.466 / value : 0
        return min(max(needed + 0.06, 0.34), 0.9)
    }
}

public enum AmbientRule {
    public static func isOn(followsNowPlaying: Bool, isPlaying: Bool, hasArtwork: Bool) -> Bool {
        followsNowPlaying && isPlaying && hasArtwork
    }

    /// Between two songs, and while one loads, the phone reports a pause: the colours stay this long.
    public static let pauseGrace = 5.0

    /// Only the music stopped: the colours wait for it instead of leaving at once.
    public static func waits(followsNowPlaying: Bool, isPlaying: Bool, hasArtwork: Bool, wasOn: Bool) -> Bool {
        wasOn && !isPlaying && followsNowPlaying && hasArtwork
    }
}

/// A small RGB picture.
public struct ArtPixels: Equatable, Sendable {
    public let width: Int
    public let height: Int
    public private(set) var colors: [ThemeRGB]

    public init(width: Int, height: Int) {
        self.width = max(width, 1)
        self.height = max(height, 1)
        colors = Array(repeating: ThemeRGB(r: 0, g: 0, b: 0), count: self.width * self.height)
    }

    /// 8-bit RGBX rows; nil when there are too few bytes.
    public init?(width: Int, height: Int, rgbx: [UInt8]) {
        guard width > 0, height > 0, rgbx.count >= width * height * 4 else { return nil }
        self.width = width
        self.height = height
        colors = (0..<width * height).map { i in
            ThemeRGB(r: Double(rgbx[i * 4]) / 255, g: Double(rgbx[i * 4 + 1]) / 255, b: Double(rgbx[i * 4 + 2]) / 255)
        }
    }

    public var rgbx: [UInt8] {
        colors.flatMap { c in [UInt8((c.r * 255).rounded()), UInt8((c.g * 255).rounded()), UInt8((c.b * 255).rounded()), 255] }
    }

    public subscript(x: Int, y: Int) -> ThemeRGB {
        get { colors[y * width + x] }
        set { colors[y * width + x] = newValue }
    }

    /// Luminance of the brightest parts.
    public var brightLuminance: Double { colors.map(\.luminance).max() ?? 0 }

    /// The brightest place text may cross, from `top` (a share of the height) down. Each block counts
    /// with its 90th percentile, so thin lines and lettering count but a stray dot does not. Needs the
    /// picture at a fair size: in a tiny copy, thin lines have already faded into grey.
    public func textLuminance(top: Double = 0.25, block: Int = 16) -> Double {
        var brightest = 0.0
        var values: [Double] = []
        values.reserveCapacity(block * block)
        for y0 in stride(from: Int(Double(height) * top), to: height, by: block) {
            for x0 in stride(from: 0, to: width, by: block) {
                values.removeAll(keepingCapacity: true)
                for y in y0..<min(y0 + block, height) {
                    for x in x0..<min(x0 + block, width) { values.append(self[x, y].luminance) }
                }
                values.sort()
                brightest = max(brightest, values[(values.count - 1) * 9 / 10])
            }
        }
        return brightest
    }

    /// Soft enough to stand behind the sharp picture inside the card.
    public func softened() -> ArtPixels { blurred(radius: max(width / 10, 1), passes: 2) }

    /// The colours behind the whole app: very soft, a little richer, and held to a brightness that
    /// keeps text readable in the dark or the light theme.
    public func ambient(isDark: Bool) -> ArtPixels {
        var out = blurred(radius: max(width / 5, 1), passes: 3)
        for i in out.colors.indices {
            out.colors[i] = Self.held(Self.enriched(out.colors[i]), isDark: isDark)
        }
        return out
    }

    static let darkCeiling = 0.045
    static let lightFloor = 0.72

    private static func enriched(_ c: ThemeRGB) -> ThemeRGB {
        let grey = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
        func push(_ v: Double) -> Double { min(max(grey + (v - grey) * 1.3, 0), 1) }
        return ThemeRGB(r: push(c.r), g: push(c.g), b: push(c.b))
    }

    /// Scales towards black (dark) or white (light) in linear light, which keeps the hue.
    private static func held(_ c: ThemeRGB, isDark: Bool) -> ThemeRGB {
        let l = c.luminance
        func map(_ f: (Double) -> Double) -> ThemeRGB {
            ThemeRGB(r: ThemeRGB.encoded(f(ThemeRGB.linear(c.r))), g: ThemeRGB.encoded(f(ThemeRGB.linear(c.g))),
                     b: ThemeRGB.encoded(f(ThemeRGB.linear(c.b))))
        }
        if isDark {
            guard l > darkCeiling else { return c }
            return map { $0 * darkCeiling / l }
        }
        guard l < lightFloor else { return c }
        let t = (lightFloor - l) / (1 - l)
        return map { $0 + (1 - $0) * t }
    }

    /// Box blur along both axes, edges repeated.
    private func blurred(radius: Int, passes: Int) -> ArtPixels {
        var out = self
        for _ in 0..<passes {
            out = out.boxed(radius: radius, dx: 1, dy: 0).boxed(radius: radius, dx: 0, dy: 1)
        }
        return out
    }

    private func boxed(radius: Int, dx: Int, dy: Int) -> ArtPixels {
        var out = self
        let count = Double(radius * 2 + 1)
        for y in 0..<height {
            for x in 0..<width {
                var r = 0.0, g = 0.0, b = 0.0
                for k in -radius...radius {
                    let c = self[min(max(x + k * dx, 0), width - 1), min(max(y + k * dy, 0), height - 1)]
                    r += c.r; g += c.g; b += c.b
                }
                out[x, y] = ThemeRGB(r: r / count, g: g / count, b: b / count)
            }
        }
        return out
    }
}
