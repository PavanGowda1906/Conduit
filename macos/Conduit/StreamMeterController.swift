import ConduitHelpers
import Foundation

/// The numbers beside a running Mirror or PC Mode: pictures per second as scrcpy counts them, the bit rate
/// from macOS's own counters, and the route. Not the delay: nothing on this Mac measures it for scrcpy.
@MainActor
final class StreamMeterController: ObservableObject {
    @Published var isWanted: Bool {
        didSet { StreamReading.setWanted(isWanted) }
    }
    @Published private(set) var lines: [ScrcpySessionKey: String] = [:]

    private let scrcpy: ScrcpySessionManager
    private var counted: [ScrcpySessionKey: (frames: Int, at: TimeInterval)] = [:]

    private static let interval: Duration = .seconds(2)
    /// scrcpy counts every second.
    private static let countLasts: TimeInterval = 3

    init(scrcpy: ScrcpySessionManager) {
        self.scrcpy = scrcpy
        isWanted = StreamReading.isWanted()
        scrcpy.reportsFrames = { [weak self] in self?.isWanted ?? false }
        scrcpy.onFrames = { [weak self] key, frames in
            self?.counted[key] = (frames, ProcessInfo.processInfo.systemUptime)
        }
    }

    /// Measures for as long as the calling task lives: the line that shows it is on screen.
    func measure(_ key: ScrcpySessionKey) async {
        defer { lines[key] = nil }
        var received = ReceivedBytes()
        var process: pid_t?
        while !Task.isCancelled {
            if let pid = scrcpy.pid(for: key), let overBridge = scrcpy.isOverBridge(key) {
                if pid != process {
                    process = pid
                    received = ReceivedBytes()
                    counted[key] = nil
                }
                let output = await ProcessRunner.run(ReceivedBytes.tool, ReceivedBytes.arguments(pid: pid),
                                                     options: .init(timeout: 3, outputLimit: 4096))
                let now = ProcessInfo.processInfo.systemUptime
                var reading = StreamReading()
                reading.mbps = received.mbps(total: output.flatMap { ReceivedBytes.parse($0.outputString, pid: pid) }, at: now)
                reading.fps = counted[key].flatMap { now - $0.at < Self.countLasts ? Double($0.frames) : nil }
                // The route alone is no measurement.
                if reading != StreamReading() { reading.route = overBridge ? (scrcpy.bridgeLeavesByCable() ? .cable : .bridge) : .usb }
                show(reading.line, for: key)
            } else {
                process = nil
                show("", for: key)
            }
            try? await Task.sleep(for: Self.interval)
        }
    }

    private func show(_ line: String, for key: ScrcpySessionKey) {
        let line = line.isEmpty ? nil : line
        if lines[key] != line { lines[key] = line }
    }
}
