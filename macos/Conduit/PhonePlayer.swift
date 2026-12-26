import ConduitHelpers
import Foundation
import ImageIO

/// The playing app's own controls. Clicks show at once and are taken back when the phone does not
/// follow. Labels and icons are held in memory only: never logged, never persisted.
@MainActor
final class PhonePlayer: ObservableObject {
    /// Nil when nothing plays, and always with a companion that has no player controls.
    @Published private(set) var state: PlayerState?
    let icons = PlayerIconStore()

    /// The connected companion has player controls: it also sends the picture itself, in full size.
    private(set) var isSupported = false
    /// Nil after a click that went through.
    var onResult: ((Error?) -> Void)?

    private var client: ConduitClient?
    private var optimism = PlayerOptimism()
    private var expiry: Task<Void, Never>?
    private var volumeSending = false
    private var volumeWanted: (package: String, level: Int, click: Int)?

    func attach(_ client: ConduitClient?) {
        self.client = client
        icons.fetch = client.map { client in { try await client.playerIcon(package: $0, icon: $1) } }
    }

    func receive(_ info: PlayerInfo) {
        isSupported = true
        let now = Date()
        optimism.receive(info.available ? PlayerState(info, receivedAt: now) : nil, at: now)
        publish()
    }

    func reset() {
        isSupported = false
        optimism = PlayerOptimism()
        volumeWanted = nil
        icons.clear()
        publish()
    }

    func trackChanged() {
        optimism.trackChanged()
        publish()
    }

    // MARK: Clicks

    func change(_ change: PlayerOptimism.Change) {
        guard let package = state?.package, client != nil, let click = optimism.expect(change, at: Date()) else { return }
        publish()
        if case .volume(let level) = change {
            volumeWanted = (package, level, click)
            sendVolume()
        } else {
            Task { await send(PlayerCommandKind(change), to: package, click: click) }
        }
    }

    func skip(seconds: Int64) {
        guard let state else { return }
        change(.seek(ms: state.skipTarget(by: seconds, at: Date())))
    }

    func press(_ button: PlayerState.Button) {
        guard let package = state?.package else { return }
        if let refusal = PlayerQuirks.refusal(button: button.id, package: package) {
            onResult?(Refusal(errorDescription: refusal))
            return
        }
        Task { await send(.button(id: button.id), to: package, click: nil) }
    }

    private struct Refusal: LocalizedError {
        let errorDescription: String?
    }

    /// One at a time, always the newest: a drag passes many levels.
    private func sendVolume() {
        guard !volumeSending, let wanted = volumeWanted else { return }
        volumeSending = true
        volumeWanted = nil
        Task {
            await send(.volume(level: UInt16(clamping: wanted.level)), to: wanted.package, click: wanted.click)
            volumeSending = false
            sendVolume()
        }
    }

    private func send(_ command: PlayerCommandKind, to package: String, click: Int?) async {
        guard let client else { return }
        do {
            do {
                try await client.playerCommand(package: package, command: command)
            } catch ConduitError.Remote(status: 403) {
                guard case .volume(let level) = command else { throw ConduitError.Remote(status: 403) }
                try await Self.setVolumeOverAdb(Int(level))
            }
            onResult?(nil)
        } catch {
            optimism.refused(click)
            publish()
            onResult?(error)
        }
    }

    /// Some phones let an app change the volume only while it is on their screen. The adb shell may.
    private static func setVolumeOverAdb(_ level: Int) async throws {
        guard let serial = AdbTarget.shared.streamingSerial else { throw ConduitError.Remote(status: 403) }
        _ = try await PhoneShell.run(serial: serial, PhoneShellCommand.setMediaVolume(level), timeout: 3)
    }

    private func publish() {
        let next = optimism.shown
        if state != next { state = next }
        if let next { icons.load(next.buttons, package: next.package) }
        expiry?.cancel()
        expiry = nil
        guard let due = optimism.nextExpiry else { return }
        expiry = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(max(due.timeIntervalSinceNow, 0) * 1_000_000_000) + 1_000_000)
            guard !Task.isCancelled, let self else { return }
            self.optimism.expire(at: Date())
            self.publish()
        }
    }
}

/// The icons of the playing app's own buttons, asked for once each.
@MainActor
final class PlayerIconStore: ObservableObject {
    enum Icon {
        case image(CGImage)
        /// The app has none that works as an icon: the label is shown.
        case missing
    }

    private struct Key: Hashable {
        let package: String
        let icon: UInt32
    }

    @Published private var icons: [Key: Icon] = [:]
    /// Shown while the next icon of the same button (liked, not liked) is on its way.
    private var latest: [String: CGImage] = [:]
    private var loading: Set<Key> = []
    /// Answers for an earlier connection are dropped.
    private var generation = 0
    var fetch: ((String, UInt32) async throws -> Data)?

    private static let capacity = 64
    private static let maxSide = 256

    /// Nil while it is on its way.
    func icon(_ button: PlayerState.Button, package: String) -> Icon? {
        if button.icon == 0 { return .missing }
        return icons[Key(package: package, icon: button.icon)]
            ?? latest["\(package)\u{1F}\(button.id)"].map { .image($0) }
    }

    func load(_ buttons: [PlayerState.Button], package: String) {
        for button in buttons where button.icon != 0 {
            let key = Key(package: package, icon: button.icon)
            if let known = icons[key] {
                remember(known, button, package)
                continue
            }
            guard !loading.contains(key), let fetch else { continue }
            loading.insert(key)
            let asked = generation
            Task { [weak self] in
                var icon: Icon?
                // Busy or a short gap: once more soon. After that the next change asks again.
                for wait in [0, 1, 3] {
                    if wait > 0 { try? await Task.sleep(for: .seconds(wait)) }
                    guard self?.generation == asked else { return }
                    do {
                        let data = try await fetch(package, button.icon)
                        icon = Self.decode(data).map { .image($0) } ?? .missing
                    } catch ConduitError.Remote(status: 404) {
                        icon = .missing
                    } catch {}
                    if icon != nil { break }
                }
                guard let self, self.generation == asked else { return }
                self.loading.remove(key)
                guard let icon else { return }
                if self.icons.count >= Self.capacity { self.icons = [:] }
                self.icons[key] = icon
                self.remember(icon, button, package)
            }
        }
    }

    func clear() {
        generation += 1
        loading = []
        latest = [:]
        if !icons.isEmpty { icons = [:] }
    }

    private func remember(_ icon: Icon, _ button: PlayerState.Button, _ package: String) {
        if latest.count >= Self.capacity { latest = [:] }
        if case .image(let image) = icon { latest["\(package)\u{1F}\(button.id)"] = image }
    }

    private static func decode(_ png: Data) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(png as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary),
              max(image.width, image.height) <= maxSide
        else { return nil }
        return image
    }
}

private extension PlayerState {
    init(_ info: PlayerInfo, receivedAt: Date) {
        self.init(package: info.package, receivedAt: receivedAt)
        isAdvancing = info.isAdvancing
        positionMs = info.positionMs
        durationMs = info.durationMs
        speed = Double(info.speedMilli) / 1000
        canSeek = info.canSeek
        canSetSpeed = info.canSetSpeed
        ratingKind = info.ratingKind == .heart ? .heart : info.ratingKind == .thumbs ? .thumbs : .none
        rating = info.rating == .up ? .up : info.rating == .down ? .down : .none
        volume = Int(info.volume)
        volumeMax = Int(info.volumeMax)
        buttons = info.buttons.map { Button(id: $0.id, label: $0.label, icon: $0.icon) }
    }
}

private extension PlayerCommandKind {
    init(_ change: PlayerOptimism.Change) {
        switch change {
        case .seek(let ms): self = .seek(positionMs: ms)
        case .rate(let rating): self = .rate(rating: rating == .up ? .up : rating == .down ? .down : .none)
        case .speed(let speed): self = .speed(milli: UInt32((speed * 1000).rounded()))
        case .volume(let level): self = .volume(level: UInt16(clamping: level))
        }
    }
}
