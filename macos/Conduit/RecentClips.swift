import AppKit
import Combine
import ConduitHelpers

/// The last clips that passed between the phone and this Mac, for the Recent Clips sheet.
///
/// In memory only (`ClipHistory`): gone after an hour, when the screen locks, when another phone takes over
/// and when Conduit quits. Never logged, never written to disk.
@MainActor
final class RecentClips: ObservableObject {
    @Published private(set) var clips: [Clip] = []

    private var history = ClipHistory()
    private var nextId = 1
    /// Runs only while there are clips.
    private var expiry: Timer?
    private var lockObserver: NSObjectProtocol?

    init() {
        lockObserver = DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.clear() }
        }
    }

    func record(_ payload: Clip.Payload, from side: Clip.Side) {
        if case .text(let t) = payload, t.isEmpty { return }
        history.push(Clip(id: nextId, from: side, date: Date(), payload: payload))
        nextId += 1
        publish()
    }

    func remove(_ id: Int) {
        history.remove(id)
        publish()
    }

    func clear() {
        guard !clips.isEmpty else { return }
        history.clear()
        publish()
    }

    private func publish() {
        clips = history.clips
        if clips.isEmpty {
            expiry?.invalidate()
            expiry = nil
        } else if expiry == nil {
            let timer = Timer(timeInterval: 60, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated {
                    guard let self, self.history.expire(now: Date()) else { return }
                    self.publish()
                }
            }
            timer.tolerance = 15
            RunLoop.main.add(timer, forMode: .common)
            expiry = timer
        }
    }
}
