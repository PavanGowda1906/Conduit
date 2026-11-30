import Foundation

/// Main-actor view of live phone telemetry (battery, Now Playing, calls, ring), fed by the Rust
/// telemetry stream. Media metadata is held in memory only: never logged, never persisted.
@MainActor
final class TelemetryStore {
    private(set) var battery: BatteryInfo?
    private(set) var media: MediaInfo?
    private(set) var call: CallInfo?
    private(set) var isRinging = false
    private(set) var lastError: String?
    var onChange: (() -> Void)?

    private var client: ConduitClient?
    private var subscription: TelemetrySubscription?

    /// Forwards Rust callbacks (background thread) to the main actor in FIFO order.
    private final class Bridge: TelemetryListener, @unchecked Sendable {
        let forward: @Sendable (TelemetryUpdate) -> Void
        init(_ forward: @escaping @Sendable (TelemetryUpdate) -> Void) { self.forward = forward }
        func onUpdate(update: TelemetryUpdate) { forward(update) }
    }

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        subscription = client.subscribeTelemetry(listener: Bridge { [weak self] update in
            DispatchQueue.main.async {
                MainActor.assumeIsolated { self?.handle(update) }
            }
        })
    }

    private func handle(_ update: TelemetryUpdate) {
        switch update {
        case .snapshot(let s):
            battery = s.battery
            media = s.media
            call = s.call
            isRinging = s.isRingingPhone
        case .battery(let b): battery = b
        case .media(let m): media = m
        case .call(let c): call = c
        case .ring(let r): isRinging = r
        case .offline:
            battery = nil
            media = nil
            call = nil
            isRinging = false
        }
        onChange?()
    }

    // MARK: Menu text

    var batteryLine: String {
        guard let b = battery else { return "Phone battery: —" }
        var line = "Phone battery: \(b.levelPct)%"
        if b.isCharging {
            let source = Self.chargeSourceLabel(b.chargeSource)
            line += source.isEmpty ? " (charging)" : " (charging, \(source))"
        }
        return line
    }

    static func chargeSourceLabel(_ source: ChargeSource) -> String {
        switch source {
        case .wireless: return "wireless"
        case .ac: return "AC"
        case .usb: return "USB"
        case .none: return ""
        }
    }

    var nowPlayingLine: String {
        guard let m = media, m.available, !m.title.isEmpty else { return "Now Playing: nothing" }
        return m.artist.isEmpty ? "Now Playing: \(m.title)" : "Now Playing: \(m.title) — \(m.artist)"
    }

    var hasMedia: Bool { media?.available == true }
    var isPlaying: Bool { media?.isPlaying == true }
    var canNext: Bool { media?.canNext == true }
    var canPrev: Bool { media?.canPrev == true }

    // MARK: Actions

    func togglePlayPause() {
        send { [isPlaying] in try await $0.mediaControl(action: isPlaying ? .pause : .play) }
    }

    func next() { send { try await $0.mediaControl(action: .next) } }

    func prev() { send { try await $0.mediaControl(action: .prev) } }

    func answerCall() { send { try await $0.callControl(action: .answer) } }

    func endCall() { send { try await $0.callControl(action: .end) } }

    func refreshWithArtwork() {
        guard let client else { return }
        Task { [weak self] in
            do {
                let info = try await client.getTelemetry(includeArtwork: true)
                guard let self else { return }
                self.battery = info.battery
                self.media = info.media
                self.call = info.call
                self.isRinging = info.isRingingPhone
                self.lastError = nil
                self.onChange?()
            } catch {
                self?.setError(Self.message(for: error))
            }
        }
    }

    func toggleRing() {
        let ringing = isRinging
        send { c in
            if ringing { try await c.ringStop() } else { try await c.ringStart(durationMs: 30_000) }
        }
    }

    private func send(_ op: @escaping @Sendable (ConduitClient) async throws -> Void) {
        guard let client else { return }
        Task { [weak self] in
            do {
                try await op(client)
                self?.setError(nil)
            } catch {
                self?.setError(Self.message(for: error))
            }
        }
    }

    private func setError(_ message: String?) {
        lastError = message
        onChange?()
    }

    private static func message(for error: Error) -> String {
        guard let e = error as? ConduitError else { return error.localizedDescription }
        switch e {
        case .NotConnected: return "Phone not connected"
        case .Timeout: return "Phone did not answer"
        case .Remote(let status):
            switch status {
            case 404: return "No active media on the phone"
            case 503: return "Notification access is off on the phone"
            default: return "Phone error \(status)"
            }
        default: return "Phone request failed"
        }
    }
}
