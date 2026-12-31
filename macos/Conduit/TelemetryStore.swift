import Combine
import ConduitHelpers
import Foundation

/// The phone's battery, observed only by the views that show it (HANDOFF Task 11). A level or
/// temperature push re-renders those, not the whole app.
@MainActor
final class PhoneBatteryModel: ObservableObject {
    @Published fileprivate(set) var battery: BatteryInfo?
}

/// Now Playing, observed only by the media card and the PC Mode tray (HANDOFF Task 11).
@MainActor
final class PhoneMediaModel: ObservableObject {
    @Published fileprivate(set) var media: MediaInfo?

    var isPlaying: Bool { media?.isPlaying == true }
}

extension MediaInfo {
    /// There is something to show: a stopped session arrives as an empty record, not as nothing.
    var isPresent: Bool { available && !title.isEmpty }
}

/// Whether there is something to show in Now Playing. Home's layout depends only on this, so a new
/// track never re-renders the dashboard.
@MainActor
final class PhoneMediaPresence: ObservableObject {
    @Published fileprivate(set) var hasMedia = false
}

/// Main-actor view of live phone telemetry (battery, Now Playing, calls, ring), fed by the Rust
/// telemetry stream. Media metadata is held in memory only: never logged, never persisted.
@MainActor
final class TelemetryStore {
    /// Battery and Now Playing live in their own small models. Their pushes do not call
    /// `onChange` (the app-wide store change); only call, ring, theme, errors and the battery
    /// appearing or going away do.
    let batteryModel = PhoneBatteryModel()
    let mediaModel = PhoneMediaModel()
    let mediaPresence = PhoneMediaPresence()
    /// The playing app's own controls; the media card observes it.
    let player = PhonePlayer()
    var battery: BatteryInfo? { batteryModel.battery }
    var media: MediaInfo? { mediaModel.media }
    private(set) var call: CallInfo? {
        didSet {
            guard call?.phase == .offHook else { return (callStarted, callControls) = (nil, nil) }
            guard callStarted == nil || call?.sinceMs != oldValue?.sinceMs else { return }
            callStarted = CallClock.start(phoneMs: call?.sinceMs ?? 0, seen: Date(), now: Date())
        }
    }
    /// While a call is up: since when, and what the phone lets this Mac do with it. nil from an older phone app.
    private(set) var callStarted: Date?
    private(set) var callControls: CallControlsInfo?
    private(set) var isRinging = false
    /// Material You palette reported by the phone (Android 12+ companions); nil while offline.
    private(set) var phoneTheme: PhoneThemeInfo?
    private(set) var lastError: String?
    var onChange: (() -> Void)?
    /// Now Playing changed (track, play state or artwork): feeds the Now Playing theme only.
    var onMediaChange: (() -> Void)?

    private var client: ConduitClient?
    private var subscription: FfiSubscription?
    /// Track whose artwork was last requested, so a track without art is asked for only once.
    private var artworkRequestedFor: String?
    private var artworkTask: Task<Void, Never>?
    private var errorExpiry: Task<Void, Never>?

    func attach(_ client: ConduitClient) {
        subscription?.cancel()
        self.client = client
        player.attach(client)
        player.onResult = { [weak self] error in self?.setError(error.map(Self.message(for:))) }
        // R-03: an ordered stream drained by one main-actor task.
        subscription = FfiSubscription(
            FfiStream<TelemetryUpdate>(),
            subscribe: { client.subscribeTelemetry(listener: $0).cancel },
            handle: { [weak self] event in self?.handle(event) }
        )
    }

    /// The client was shut down (R-01): cancel its subscriptions and let go of it.
    func detach() {
        subscription?.cancel()
        subscription = nil
        artworkTask?.cancel()
        artworkTask = nil
        client = nil
        player.attach(nil)
        // The feed's final `.offline` push may never arrive now: apply it here.
        handle(.offline)
    }

    private func handle(_ update: TelemetryUpdate) {
        let hadBattery = battery != nil
        let kind: TelemetryRouting.Kind
        switch update {
        case .snapshot(let s):
            kind = .snapshot
            setBattery(s.battery)
            setMedia(s.media)
            call = s.call
            isRinging = s.isRingingPhone
        case .battery(let b):
            kind = .battery
            setBattery(b)
        case .media(let m):
            kind = .media
            setMedia(m)
        case .player(let p):
            kind = .player
            player.receive(p)
        case .call(let c):
            kind = .call
            call = c
        case .callControls(let c):
            kind = .callControls
            // Also a moment before the phone says that the call was answered.
            callControls = c
        case .ring(let r):
            kind = .ring
            isRinging = r
        case .theme(let t):
            kind = .theme
            phoneTheme = t
        case .offline:
            kind = .offline
            setBattery(nil)
            setMedia(nil)
            player.reset()
            artworkRequestedFor = nil
            artworkTask?.cancel()
            artworkTask = nil
            call = nil
            isRinging = false
            phoneTheme = nil
            lastSentMacTheme = nil
            macThemeTask?.cancel()
            macThemeTask = nil
        }
        // Task 11: battery levels and Now Playing stay in their own models.
        guard TelemetryRouting.needsAppWideChange(kind, batteryPresenceChanged: hadBattery != (battery != nil)) else { return }
        onChange?()
    }

    // MARK: Companion theme

    private var lastSentMacTheme: MacThemeInfo?
    private var macThemeTask: Task<Void, Never>?

    /// Sends the Mac's palette so the phone companion UI can match it. Debounced and deduplicated;
    /// only after the phone has synced telemetry. Older companions answer 404, which is ignored.
    func syncMacTheme(_ theme: MacThemeInfo) {
        guard let client, battery != nil, theme != lastSentMacTheme else { return }
        macThemeTask?.cancel()
        macThemeTask = Task { [weak self] in
            // Theme switches animate through several published changes: send the settled one.
            try? await Task.sleep(nanoseconds: 250_000_000)
            guard !Task.isCancelled else { return }
            do {
                try await client.setMacTheme(theme: theme)
                self?.lastSentMacTheme = theme
            } catch {
                // Older companion or dropped tunnel: the next sync retries.
            }
        }
    }

    // MARK: Artwork

    /// Live media pushes never carry album art (it would flood the tunnel), so keep the art of
    /// the track already shown and fetch it once per new track. Works the same over USB or Wi-Fi.
    private func setBattery(_ b: BatteryInfo?) {
        if batteryModel.battery != b { batteryModel.battery = b }
    }

    /// Publishes to the media model only on a real change, then tells the theme.
    private func publishMedia(_ m: MediaInfo?) {
        guard mediaModel.media != m else { return }
        mediaModel.media = m
        let present = m?.isPresent == true
        if mediaPresence.hasMedia != present { mediaPresence.hasMedia = present }
        onMediaChange?()
    }

    private func setMedia(_ incoming: MediaInfo?) {
        guard var next = incoming else {
            publishMedia(nil)
            return
        }
        if next.artworkJpeg == nil, let prev = media, Self.trackKey(prev) == Self.trackKey(next) {
            next.artworkJpeg = prev.artworkJpeg
        }
        if let prev = media, Self.trackKey(prev) != Self.trackKey(next) { player.trackChanged() }
        publishMedia(next)
        guard next.available, next.artworkJpeg == nil else { return }
        let key = Self.trackKey(next)
        guard key != artworkRequestedFor else { return }
        artworkRequestedFor = key
        fetchArtwork(for: key)
    }

    private func fetchArtwork(for key: String) {
        guard let client else { return }
        artworkTask?.cancel()
        artworkTask = Task { [weak self] in
            // Let a burst of pushes for one track change settle before asking.
            try? await Task.sleep(nanoseconds: 300_000_000)
            // A companion with player controls sends the picture by itself, and a sharper one.
            guard !Task.isCancelled, self?.player.isSupported == false else { return }
            guard let info = try? await client.getTelemetry(includeArtwork: true) else { return }
            let m = info.media
            guard let self, !Task.isCancelled, Self.trackKey(m) == key else { return }
            self.publishMedia(m)
        }
    }

    /// Identity of a track (never logged).
    private static func trackKey(_ m: MediaInfo) -> String {
        "\(m.package)\u{1F}\(m.title)\u{1F}\(m.artist)\u{1F}\(m.album)"
    }

    // MARK: Menu text

    static func chargeSourceLabel(_ source: ChargeSource) -> String {
        switch source {
        case .wireless: return "wireless"
        case .ac: return "AC"
        case .usb: return "USB"
        case .none: return ""
        }
    }

    var isPlaying: Bool { media?.isPlaying == true }
    var canNext: Bool { media?.canNext == true }
    var canPrev: Bool { media?.canPrev == true }

    // MARK: Actions

    func togglePlayPause() {
        send { [isPlaying] in try await $0.mediaControl(action: isPlaying ? .pause : .play) }
    }

    func next() { send { try await $0.mediaControl(action: .next) } }

    func prev() { send { try await $0.mediaControl(action: .prev) } }

    /// `done` gets why it did not work, or nil.
    func answerCall(done: ((String?) -> Void)? = nil) { controlCall(.answer, done) }

    func endCall(done: ((String?) -> Void)? = nil) { controlCall(.end, done) }

    /// Mute, hold, a key or where it is heard. The phone tells what came of it.
    func callCommand(_ command: CallCommand, done: ((String?) -> Void)? = nil) {
        send({ try await $0.callCommand(command: command) }, refused: "Call control is off in Conduit on the phone",
             impossible: "The phone can't do that with this call", done: done)
    }

    /// For "Call a number": the people who fit, for the moment only. Nothing of it is logged or kept.
    func findContacts(_ text: String) async -> ContactSearch.Answer {
        guard let client else { return .failed }
        do {
            let found = try await client.findContacts(text: text, limit: ContactSearch.limit)
            guard found.isAllowed else { return .notAllowed }
            return .people(found.people.compactMap { ContactMatch(name: $0.name, number: $0.number, kind: $0.kind, isFavourite: $0.isFavourite) })
        } catch ConduitError.NotFound, ConduitError.Remote(status: 404) {
            return .tooOld
        } catch {
            return .failed
        }
    }

    private func controlCall(_ action: CallAction, _ done: ((String?) -> Void)?) {
        send({ try await $0.callControl(action: action) }, refused: "Call control is off in Conduit on the phone", done: done)
    }

    func refreshWithArtwork() {
        guard let client else { return }
        Task { [weak self] in
            do {
                let info = try await client.getTelemetry(includeArtwork: self?.player.isSupported == false)
                guard let self else { return }
                self.setBattery(info.battery)
                self.setMedia(info.media)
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

    private func send(_ op: @escaping @Sendable (ConduitClient) async throws -> Void, refused: String? = nil, impossible: String? = nil,
                      done: ((String?) -> Void)? = nil) {
        guard let client else {
            done?("Phone not connected")
            return
        }
        Task { [weak self] in
            do {
                try await op(client)
                self?.setError(nil)
                done?(nil)
            } catch {
                var message = Self.message(for: error)
                if let refused, case .Remote(status: 403)? = error as? ConduitError { message = refused }
                if let impossible, case .Remote(status: 409)? = error as? ConduitError { message = impossible }
                self?.setError(message)
                done?(message)
            }
        }
    }

    /// Each is about one click, so it goes by itself after a while.
    private func setError(_ message: String?) {
        errorExpiry?.cancel()
        errorExpiry = message == nil ? nil : Task { [weak self] in
            try? await Task.sleep(nanoseconds: 6_000_000_000)
            if !Task.isCancelled { self?.setError(nil) }
        }
        // A volume drag succeeds many times a second.
        guard lastError != message else { return }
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
            case 403: return "For the volume, this phone needs the cable, or Screen over Wi-Fi turned on in Settings"
            case 404: return "No active media on the phone"
            case 409: return "The phone cannot do that right now"
            case 503: return "Notification access is off on the phone"
            default: return "Phone error \(status)"
            }
        default: return "Phone request failed"
        }
    }
}
