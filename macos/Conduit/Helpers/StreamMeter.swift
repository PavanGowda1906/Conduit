import Foundation

/// The small line of numbers about a running picture. Off until the user turns it on in Settings.
/// Measured numbers only: what isn't known isn't shown.
public struct StreamReading: Equatable, Sendable {
    public enum Route: Equatable, Sendable {
        case usb, bridge, cable, tunnel
    }

    /// Pictures shown per second.
    public var fps: Double?
    /// Nothing measures it for scrcpy.
    public var delayMs: Double?
    /// What came in, with the sound if the window carries it.
    public var mbps: Double?
    public var route: Route?

    public init(fps: Double? = nil, delayMs: Double? = nil, mbps: Double? = nil, route: Route? = nil) {
        self.fps = fps
        self.delayMs = delayMs
        self.mbps = mbps
        self.route = route
    }

    public var line: String {
        var parts: [String] = []
        if let fps { parts.append(String(format: "%.0f fps", fps)) }
        if let delayMs { parts.append(String(format: "%.0f ms", delayMs)) }
        if let mbps { parts.append(String(format: "%.1f Mbit/s", mbps)) }
        switch route {
        case .usb: parts.append("USB")
        case .bridge: parts.append("Wi-Fi")
        case .cable: parts.append("Ethernet")
        case .tunnel: parts.append("Conduit link")
        case nil: break
        }
        return parts.joined(separator: "  ·  ")
    }

    public static func isWanted(in defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: DefaultsKey.streamMeter.rawValue)
    }

    public static func setWanted(_ on: Bool, in defaults: UserDefaults = .standard) {
        defaults.set(on, forKey: DefaultsKey.streamMeter.rawValue)
    }
}

/// scrcpy's `--print-fps`: one line a second.
public enum FrameLine {
    public static func parse(_ line: String) -> Int? {
        guard line.hasPrefix("INFO: ") else { return nil }
        let words = line.dropFirst(6).split(separator: " ", omittingEmptySubsequences: false)
        guard words.count >= 2, words[1] == "fps", words.count == 2 || words[2].hasPrefix("(+"),
              !words[0].isEmpty, words[0].allSatisfy({ $0.isASCII && $0.isNumber }) else { return nil }
        return Int(words[0])
    }
}

/// How much a process received, from macOS's own counters (`nettop`): scrcpy gets everything through adb on
/// this Mac, over the cable and over Wi-Fi.
///
/// Asked anew for each reading. Left running, nettop spins on a full core once its parent is gone.
public struct ReceivedBytes: Sendable {
    public static let tool = "/usr/bin/nettop"

    public static func arguments(pid: Int32) -> [String] {
        ["-P", "-x", "-L", "1", "-J", "bytes_in", "-p", String(pid)]
    }

    /// The row `name.pid,bytes,`.
    public static func parse(_ output: String, pid: Int32) -> UInt64? {
        for line in output.split(whereSeparator: \.isNewline) {
            let fields = line.split(separator: ",", omittingEmptySubsequences: false)
            guard fields.count >= 3, fields[fields.count - 3].hasSuffix(".\(pid)") else { continue }
            return UInt64(fields[fields.count - 2])
        }
        return nil
    }

    private var last: (total: UInt64, at: TimeInterval)?

    public init() {}

    /// Megabits per second since the reading before; nil without one.
    public mutating func mbps(total: UInt64?, at now: TimeInterval) -> Double? {
        let before = last
        last = total.map { ($0, now) }
        // A closed connection takes its bytes out of the total.
        guard let total, let before, total >= before.total, now > before.at else { return nil }
        return Double(total - before.total) * 8 / 1_000_000 / (now - before.at)
    }
}
