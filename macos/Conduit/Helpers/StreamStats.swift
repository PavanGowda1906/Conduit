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
    }

    public static let stallMs = 200.0

    private var bestDelayUs: Double?
    private var windowStart: TimeInterval?
    private var lastArrival: TimeInterval?
    private var delaysUs: [Double] = []
    private var bytes = 0
    private var maxGap = 0.0
    private var stalls = 0

    public init() {}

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
            stalls: stalls
        )
        windowStart = now
        delaysUs.removeAll(keepingCapacity: true)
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
