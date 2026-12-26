/// How much picture the phone's camera sends. 1080p is what Conduit always asked for: the size alone, and
/// scrcpy's own bit rate.
public enum CameraQuality: String, CaseIterable, Sendable {
    case saver, hd, fhd, max

    public init(saved: String?) { self = saved.flatMap(CameraQuality.init) ?? .fhd }

    public var title: String {
        switch self {
        case .saver: return "Saver"
        case .hd: return "720p"
        case .fhd: return "1080p"
        case .max: return "Max"
        }
    }

    /// Longest side. Never the sensor's own size: over 1920 px some phones' encoders need several tries, so
    /// only Max goes further.
    public var maxSize: Int {
        switch self {
        case .saver: return 960
        case .hd: return 1280
        case .fhd: return 1920
        case .max: return 2560
        }
    }

    public var bitRate: Int? {
        switch self {
        case .saver: return 2_000_000
        case .hd: return 6_000_000
        case .fhd: return nil
        case .max: return 16_000_000
        }
    }
}
