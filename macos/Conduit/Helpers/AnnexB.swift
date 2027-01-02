import Foundation

/// Pure H.264 Annex-B parsing for the wireless VideoToolbox viewer (no I/O, no logging).
///
/// The phone sends access units in Annex-B form (`00 00 00 01` / `00 00 01` start codes).
/// VideoToolbox wants SPS/PPS for `CMVideoFormatDescriptionCreateFromH264ParameterSets` and
/// picture NAL units in AVCC form (each prefixed by a 4-byte big-endian length).
public enum AnnexB {
    public enum NalType: UInt8, Sendable {
        case slice = 1
        case idr = 5
        case sei = 6
        case sps = 7
        case pps = 8
        case accessUnitDelimiter = 9
        case endOfSequence = 10
        case endOfStream = 11
        case filler = 12
    }

    /// One NAL unit: header byte and payload, without the start code.
    public struct Nal: Equatable, Sendable {
        public let data: Data

        public init(data: Data) {
            self.data = data
        }

        public var typeCode: UInt8 { data.first.map { $0 & 0x1F } ?? 0 }
        public var type: NalType? { NalType(rawValue: typeCode) }
    }

    /// Splits an Annex-B byte stream into NAL units. Bytes before the first start code are
    /// ignored; trailing zero bytes of a unit (the leading zero of a 4-byte start code or
    /// `trailing_zero_8bits`) are trimmed. Empty units are skipped.
    public static func split(_ stream: Data) -> [Nal] {
        let bytes = [UInt8](stream)
        let n = bytes.count
        var starts: [(code: Int, payload: Int)] = []
        var i = 0
        while i + 2 < n {
            if bytes[i] == 0, bytes[i + 1] == 0, bytes[i + 2] == 1 {
                starts.append((i, i + 3))
                i += 3
            } else {
                i += 1
            }
        }
        var out: [Nal] = []
        out.reserveCapacity(starts.count)
        for (idx, s) in starts.enumerated() {
            var end = idx + 1 < starts.count ? starts[idx + 1].code : n
            while end > s.payload, bytes[end - 1] == 0 { end -= 1 }
            guard end > s.payload else { continue }
            out.append(Nal(data: Data(bytes[s.payload..<end])))
        }
        return out
    }

    /// Latest SPS and PPS found in `nals`.
    public static func parameterSets(in nals: [Nal]) -> (sps: Data, pps: Data)? {
        guard let sps = nals.last(where: { $0.type == .sps })?.data,
              let pps = nals.last(where: { $0.type == .pps })?.data
        else { return nil }
        return (sps, pps)
    }

    public static func containsIDR(_ nals: [Nal]) -> Bool {
        nals.contains { $0.type == .idr }
    }

    /// Picture data for one `CMSampleBuffer`: every NAL unit except parameter sets, delimiters and
    /// filler, each prefixed by its 4-byte big-endian length. Empty when nothing decodable remains.
    public static func avccSample(from nals: [Nal]) -> Data {
        let skip: Set<UInt8> = [
            NalType.sps.rawValue, NalType.pps.rawValue, NalType.accessUnitDelimiter.rawValue,
            NalType.filler.rawValue, NalType.endOfSequence.rawValue, NalType.endOfStream.rawValue,
        ]
        var out = Data()
        for nal in nals where !skip.contains(nal.typeCode) && nal.data.count <= Int(UInt32.max) {
            var len = UInt32(nal.data.count).bigEndian
            withUnsafeBytes(of: &len) { out.append(contentsOf: $0) }
            out.append(nal.data)
        }
        return out
    }

    /// Convenience used by tests: Annex-B access unit -> AVCC sample bytes.
    public static func avcc(_ stream: Data) -> Data {
        avccSample(from: split(stream))
    }
}

/// Where the video sits inside the viewer and how a click maps to phone coordinates.
public struct VideoGeometry: Equatable, Sendable {
    /// Decoded picture size before rotation.
    public let videoWidth: Double
    public let videoHeight: Double
    /// Clockwise display rotation (0 / 90 / 180 / 270).
    public let rotation: Int

    public init(videoWidth: Double, videoHeight: Double, rotation: Int) {
        self.videoWidth = max(videoWidth, 1)
        self.videoHeight = max(videoHeight, 1)
        let r = ((rotation % 360) + 360) % 360
        self.rotation = [0, 90, 180, 270].contains(r) ? r : 0
    }

    public var isQuarterTurn: Bool { rotation == 90 || rotation == 270 }

    /// Upright size as the user sees it.
    public var displayWidth: Double { isQuarterTurn ? videoHeight : videoWidth }
    public var displayHeight: Double { isQuarterTurn ? videoWidth : videoHeight }
    public var aspect: Double { displayWidth / displayHeight }

    /// Aspect-fit rectangle inside a `boundsWidth` x `boundsHeight` view (origin top-left).
    public func fitted(boundsWidth: Double, boundsHeight: Double) -> (x: Double, y: Double, width: Double, height: Double) {
        guard boundsWidth > 0, boundsHeight > 0 else { return (0, 0, 0, 0) }
        let scale = min(boundsWidth / displayWidth, boundsHeight / displayHeight)
        let w = displayWidth * scale
        let h = displayHeight * scale
        return ((boundsWidth - w) / 2, (boundsHeight - h) / 2, w, h)
    }

    /// Maps a view point (origin top-left) to normalized 0...1 coordinates of the un-rotated
    /// phone picture. Nil outside the picture.
    public func normalizedPoint(x: Double, y: Double, boundsWidth: Double, boundsHeight: Double) -> (x: Double, y: Double)? {
        let r = fitted(boundsWidth: boundsWidth, boundsHeight: boundsHeight)
        guard r.width > 0, r.height > 0 else { return nil }
        let u = (x - r.x) / r.width
        let v = (y - r.y) / r.height
        guard (0...1).contains(u), (0...1).contains(v) else { return nil }
        return unrotated(u, v)
    }

    /// Like `normalizedPoint`, but a point outside the picture is pulled onto its nearest edge
    /// (a drag that leaves the picture keeps going along the phone's edge instead of stopping).
    /// Nil only when there is no picture area.
    public func clampedNormalizedPoint(x: Double, y: Double, boundsWidth: Double, boundsHeight: Double) -> (x: Double, y: Double)? {
        let r = fitted(boundsWidth: boundsWidth, boundsHeight: boundsHeight)
        guard r.width > 0, r.height > 0 else { return nil }
        let u = min(max((x - r.x) / r.width, 0), 1)
        let v = min(max((y - r.y) / r.height, 0), 1)
        return unrotated(u, v)
    }

    /// A view-space movement (top-left origin, points) as a fraction of the un-rotated phone
    /// picture, for scroll deltas. Nil when there is no picture area.
    public func normalizedDelta(dx: Double, dy: Double, boundsWidth: Double, boundsHeight: Double) -> (dx: Double, dy: Double)? {
        let r = fitted(boundsWidth: boundsWidth, boundsHeight: boundsHeight)
        guard r.width > 0, r.height > 0, dx.isFinite, dy.isFinite else { return nil }
        let du = dx / r.width
        let dv = dy / r.height
        switch rotation {
        case 90: return (dv, -du)
        case 180: return (-du, -dv)
        case 270: return (-dv, du)
        default: return (du, dv)
        }
    }

    /// Undoes the clockwise display rotation of picture coordinates (u, v).
    private func unrotated(_ u: Double, _ v: Double) -> (x: Double, y: Double) {
        switch rotation {
        case 90: return (v, 1 - u)
        case 180: return (1 - u, 1 - v)
        case 270: return (1 - v, u)
        default: return (u, v)
        }
    }
}

/// Which pipeline a Mirror / Camera click uses, in priority order.
public enum PhoneStreamRoute: Equatable, Sendable {
    /// scrcpy over adb (USB attached): lowest latency, PC Mode virtual displays.
    case usbScrcpy
    /// Stock scrcpy over Wi-Fi through the encrypted ADB bridge: full USB parity.
    case bridgeScrcpy
    /// Native H.264 through the encrypted Protocol v3 tunnel (MediaProjection + accessibility
    /// taps). For Mirror no longer chosen automatically (user decision, 2026-12-13): it is far below scrcpy
    /// (a capture prompt, slow input, no PC Mode), so off the cable Conduit offers scrcpy over the
    /// bridge or says what brings it back. Kept for the code paths that can still be running.
    case wirelessH264
    case unavailable(String)

    /// Off the cable with no scrcpy bridge yet, unless the caller knows better.
    public static let bridgeNeededHint = "Plug the phone in once to turn on scrcpy over Wi-Fi"

    public static func choose(
        tunnelActive: Bool,
        wifiRoute: Bool,
        usbAdbAttached: Bool,
        scrcpyAvailable: Bool,
        bridgeReady: Bool = false,
        bridgeHint: String? = nil
    ) -> PhoneStreamRoute {
        if usbAdbAttached || (tunnelActive && !wifiRoute) {
            return scrcpyAvailable ? .usbScrcpy : .unavailable("scrcpy is missing on the Mac")
        }
        if tunnelActive && wifiRoute && bridgeReady && scrcpyAvailable { return .bridgeScrcpy }
        if tunnelActive && wifiRoute {
            return .unavailable(scrcpyAvailable ? (bridgeHint ?? bridgeNeededHint) : "scrcpy is missing on the Mac")
        }
        return .unavailable("Connect your phone")
    }

    /// Runs stock scrcpy (USB or bridge), so PC Mode and App Windows work.
    public var isScrcpy: Bool {
        self == .usbScrcpy || self == .bridgeScrcpy
    }

    /// scrcpy shows the camera from Android 12 on; before it the phone's app does. `sdk`: nil while unknown.
    public func forCamera(sdk: Int?) -> PhoneStreamRoute {
        guard isScrcpy, let sdk, sdk < 31 else { return self }
        return .wirelessH264
    }

    /// `medium`: what carries the connection ("Wi-Fi", "Ethernet"; `TunnelModel.routeShortName`).
    public func subtitle(over medium: String) -> String {
        switch self {
        case .usbScrcpy: return "By cable"
        case .bridgeScrcpy: return "Over \(medium)"
        case .wirelessH264: return "Over \(medium), through the phone's app"
        case .unavailable(let why): return why
        }
    }
}
