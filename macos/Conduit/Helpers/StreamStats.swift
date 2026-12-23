import Foundation

/// Smoothness numbers for the no-adb mirror, from frame arrival times alone (no clock sync).
///
/// Each frame's one-way delay is `arrival - pts` plus an unknown clock offset. The smallest
/// such delay seen in the stream is the best the path did, so `delay - min` is how late a frame
/// was compared with the best case (queueing, Wi-Fi retries, encoder bursts). Its p50/p95 are
/// the jitter numbers to tune against; gaps between arrivals show stalls (a still screen still
/// repeats a frame every 100 ms, so a gap over 200 ms is a real stall). Sizes and times only,
/// never frame contents.
public struct StreamStats: Sendable {
    public struct Summary: Equatable, Sendable {
        public var frames: Int
        public var seconds: Double
        public var fps: Double
        public var kbps: Double
        /// Median and 95th percentile lateness against the stream's best delay, ms.
        public var lateP50Ms: Double
        public var lateP95Ms: Double
        public var maxGapMs: Double
        /// Arrival gaps over `stallMs`.
        public var stalls: Int
        /// Capture (phone timestamp) to arrival on this Mac, with the clock offset measured over
        /// the control channel (`ClockOffset`); nil until an offset is known (older phones).
        public var latencyP50Ms: Double? = nil
        public var latencyP95Ms: Double? = nil
    }

    public static let stallMs = 200.0

    private var bestDelayUs: Double?
    private var windowStart: TimeInterval?
    private var lastArrival: TimeInterval?
    private var delaysUs: [Double] = []
    private var bytes = 0
    private var maxGap = 0.0
    private var stalls = 0
    /// phone_us = mac_us + offset, from `ClockOffset.best`.
    private var phoneClockOffsetUs: Double?
    private var latenciesUs: [Double] = []

    public init() {}

    /// The phone-minus-Mac clock offset (µs) from `ClockOffset`; frames after it get an absolute
    /// capture-to-arrival latency.
    public mutating func setPhoneClockOffset(us: Double) {
        phoneClockOffsetUs = us
    }

    /// One picture frame (not a parameter-set-only one): Mac monotonic `arrival` seconds, the
    /// phone's `ptsUs`, and its encoded size.
    public mutating func record(arrival: TimeInterval, ptsUs: UInt64, bytes size: Int) {
        if windowStart == nil { windowStart = arrival }
        if let last = lastArrival {
            let gap = (arrival - last) * 1000
            maxGap = max(maxGap, gap)
            if gap > Self.stallMs { stalls += 1 }
        }
        lastArrival = arrival
        let delay = arrival * 1_000_000 - Double(ptsUs)
        bestDelayUs = min(bestDelayUs ?? delay, delay)
        delaysUs.append(delay)
        if let offset = phoneClockOffsetUs {
            // pts on the Mac clock = pts - offset.
            latenciesUs.append(arrival * 1_000_000 - (Double(ptsUs) - offset))
        }
        bytes += max(size, 0)
    }

    /// The numbers since the last summary, then a fresh window (the best delay is kept: it
    /// belongs to the whole stream). Nil when no frame arrived.
    public mutating func takeSummary(now: TimeInterval) -> Summary? {
        guard let start = windowStart, !delaysUs.isEmpty, let best = bestDelayUs else { return nil }
        let seconds = max(now - start, 0.001)
        let late = delaysUs.map { ($0 - best) / 1000 }.sorted()
        let summary = Summary(
            frames: delaysUs.count,
            seconds: seconds,
            fps: Double(delaysUs.count) / seconds,
            kbps: Double(bytes) * 8 / 1000 / seconds,
            lateP50Ms: Self.percentile(late, 0.50),
            lateP95Ms: Self.percentile(late, 0.95),
            maxGapMs: maxGap,
            stalls: stalls,
            latencyP50Ms: latenciesUs.isEmpty ? nil : Self.percentile(latenciesUs.sorted(), 0.50) / 1000,
            latencyP95Ms: latenciesUs.isEmpty ? nil : Self.percentile(latenciesUs.sorted(), 0.95) / 1000
        )
        windowStart = now
        delaysUs.removeAll(keepingCapacity: true)
        latenciesUs.removeAll(keepingCapacity: true)
        bytes = 0
        maxGap = 0
        stalls = 0
        return summary
    }

    /// A new stream: everything, including the best delay, starts over.
    public mutating func reset() {
        self = StreamStats()
    }

    static func percentile(_ sorted: [Double], _ q: Double) -> Double {
        guard !sorted.isEmpty else { return 0 }
        let i = Int((Double(sorted.count - 1) * q).rounded())
        return sorted[min(max(i, 0), sorted.count - 1)]
    }
}

/// Phone-to-Mac clock offset for the latency harness (plan Phase 2.1), NTP style: the Mac sends
/// at `macSendUs`, the phone answers its monotonic clock, the answer arrives at `macRecvUs`. The
/// sample with the smallest round trip bounds the error best (at most half its RTT).
public enum ClockOffset {
    public struct Sample: Equatable, Sendable {
        public var macSendUs: Double
        public var phoneUs: Double
        public var macRecvUs: Double
        public init(macSendUs: Double, phoneUs: Double, macRecvUs: Double) {
            self.macSendUs = macSendUs
            self.phoneUs = phoneUs
            self.macRecvUs = macRecvUs
        }
        public var rttUs: Double { macRecvUs - macSendUs }
        /// phone - Mac, assuming the phone read its clock halfway.
        public var offsetUs: Double { phoneUs - (macSendUs + macRecvUs) / 2 }
    }

    /// The lowest-RTT sample's offset and its error bound (RTT / 2); nil without a usable sample.
    public static func best(_ samples: [Sample]) -> (offsetUs: Double, errorUs: Double)? {
        guard let s = samples.filter({ $0.rttUs >= 0 }).min(by: { $0.rttUs < $1.rttUs }) else { return nil }
        return (s.offsetUs, s.rttUs / 2)
    }
}
