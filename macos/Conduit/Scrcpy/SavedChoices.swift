import Foundation

// What the Mirror and Camera pages remember between starts (the Linux app's `prefs.rs`), as property
// lists for UserDefaults. Every value is read on its own: one that is missing, junk or no longer
// offered falls back to the default and leaves the others alone.

/// The Mirror's quality and switches. A recording's path and the renderer are not the user's choices.
public struct SavedMirrorChoices: Equatable, Sendable {
    public static let sizes = [1920, 1280, 1024, 800]
    public static let frameRates = [30, 60, 90, 120]
    /// Mbit/s.
    public static let bitRates = 4...24

    public var preset: ScrcpyQualityPreset
    public var options: ScrcpyScreenOptions

    public init(preset: ScrcpyQualityPreset?, options: ScrcpyScreenOptions) {
        self.preset = preset ?? .balanced
        self.options = options
    }

    public init(saved: [String: Any]?) {
        let saved = saved ?? [:]
        // `wifi` belongs to a route, nobody picks it.
        let named = (saved["preset"] as? String).flatMap(ScrcpyQualityPreset.init)
        preset = named == .wifi ? .balanced : named ?? .balanced
        var o = ScrcpyScreenOptions.preset(preset)
        o.maxSize = Self.offered(saved["maxSize"], Self.sizes, or: o.maxSize)
        o.maxFPS = Self.offered(saved["maxFPS"], Self.frameRates, or: o.maxFPS)
        if let mbps = Self.number(saved["mbps"]) {
            o.bitRate = min(max(mbps, Self.bitRates.lowerBound), Self.bitRates.upperBound) * 1_000_000
        }
        o.codec = (saved["codec"] as? String).flatMap(ScrcpyVideoCodec.init) ?? o.codec
        o.rotationLock = Self.rotation(saved["rotation"])
        for (key, path) in Self.switches { o[keyPath: path] = Self.flag(saved[key]) ?? o[keyPath: path] }
        options = o
    }

    public var saved: [String: Any] {
        var out: [String: Any] = ["preset": preset.rawValue, "maxSize": options.maxSize ?? 0, "maxFPS": options.maxFPS ?? 0,
                                  "codec": options.codec.rawValue]
        if let rate = options.bitRate { out["mbps"] = rate / 1_000_000 }
        switch options.rotationLock {
        case .unlocked: break
        case .initial: out["rotation"] = "initial"
        case .locked(let degrees): out["rotation"] = "\(degrees)"
        }
        for (key, path) in Self.switches { out[key] = options[keyPath: path] }
        return out
    }

    private static var switches: [(String, WritableKeyPath<ScrcpyScreenOptions, Bool>)] {
        [("sound", \.audioEnabled), ("stayAwake", \.stayAwake), ("screenOff", \.screenOff),
         ("alwaysOnTop", \.alwaysOnTop), ("borderless", \.borderless), ("flexDisplay", \.flexDisplay)]
    }

    /// 0 is "Native" and "Auto".
    private static func offered(_ value: Any?, _ choices: [Int], or preset: Int?) -> Int? {
        guard let n = number(value) else { return preset }
        return n == 0 ? nil : choices.contains(n) ? n : preset
    }

    private static func rotation(_ value: Any?) -> ScrcpyRotationLock {
        switch value as? String {
        case "initial": return .initial
        case let text?: return [0, 90, 180, 270].first { "\($0)" == text }.map { .locked(degrees: $0) } ?? .unlocked
        case nil: return .unlocked
        }
    }

    /// UserDefaults gives switches and numbers back as `NSNumber`; a `true` is no size.
    static func number(_ value: Any?) -> Int? {
        guard let n = value as? NSNumber, !isFlag(n), let exact = Int(exactly: n.doubleValue.rounded()) else { return nil }
        return exact
    }

    private static func flag(_ value: Any?) -> Bool? {
        guard let n = value as? NSNumber, isFlag(n) else { return nil }
        return n.boolValue
    }

    static func isFlag(_ n: NSNumber) -> Bool { CFGetTypeID(n) == CFBooleanGetTypeID() }
}

/// Lens, angle, shape and zoom of the camera. The torch is left out: it never lights by itself.
public struct SavedCameraChoices: Equatable, Sendable {
    public static let zooms = 1.0...5.0
    public static let shapes: [String: ScrcpyCameraAspectRatio] = ["sensor": .sensor, "4:3": .fourByThree, "16:9": .sixteenByNine]

    public var facing: ScrcpyCameraFacing
    /// "0", "90", "180" or "270"; nil follows the phone.
    public var angle: String?
    public var aspectRatio: ScrcpyCameraAspectRatio?
    /// nil: no zoom.
    public var zoom: Double?

    public init(facing: ScrcpyCameraFacing, angle: String?, aspectRatio: ScrcpyCameraAspectRatio?, zoom: Double?) {
        self.facing = facing
        self.angle = angle
        self.aspectRatio = aspectRatio
        self.zoom = zoom
    }

    public init(saved: [String: Any]?) {
        let saved = saved ?? [:]
        facing = (saved["lens"] as? String).flatMap(ScrcpyCameraFacing.init) ?? .back
        angle = (saved["angle"] as? String).flatMap { ScrcpyCommandBuilder.captureOrientations.contains($0) ? $0 : nil }
        aspectRatio = (saved["shape"] as? String).flatMap { Self.shapes[$0] }
        let number = (saved["zoom"] as? NSNumber).flatMap { SavedMirrorChoices.isFlag($0) ? nil : $0.doubleValue }
        zoom = number.flatMap { $0.isFinite && $0 > Self.zooms.lowerBound ? min($0, Self.zooms.upperBound) : nil }
    }

    public var saved: [String: Any] {
        var out: [String: Any] = ["lens": facing.rawValue]
        if let angle { out["angle"] = angle }
        if let shape = Self.shapes.first(where: { $0.value == aspectRatio })?.key { out["shape"] = shape }
        if let zoom { out["zoom"] = zoom }
        return out
    }
}
