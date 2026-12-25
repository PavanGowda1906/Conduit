import Foundation

/// The phone list in memory, saved in the background.
///
/// `save` is never called with the lock held, nor on the caller's thread. Writing UserDefaults
/// tells SwiftUI at once, on the writing thread, and SwiftUI then waits for the view update that
/// is running. That update may be a page reading this very list: with the lock held, both waited
/// for each other and the app froze (2026-12-25).
public final class PhoneRosterStore: @unchecked Sendable {
    private let lock = NSLock()
    private let queue = DispatchQueue(label: "com.conduit.mac.phone-list", qos: .userInitiated)
    private let load: () -> PhoneRoster
    private let save: (PhoneRoster) -> Void
    private var cached: PhoneRoster?

    public init(load: @escaping () -> PhoneRoster, save: @escaping (PhoneRoster) -> Void) {
        self.load = load
        self.save = save
    }

    public var roster: PhoneRoster {
        lock.lock()
        defer { lock.unlock() }
        return current()
    }

    /// `body` must not call back into this store.
    @discardableResult
    public func update<T>(_ body: (inout PhoneRoster) -> T) -> T {
        lock.lock()
        let before = current()
        var next = before
        let result = body(&next)
        cached = next
        lock.unlock()
        // Saves whatever is newest when its turn comes, so an older list never overwrites a newer one.
        if next != before { queue.async { [self] in save(roster) } }
        return result
    }

    /// Waits for the saves so far. Never call it while a view updates.
    public func flush() {
        queue.sync {}
    }

    private func current() -> PhoneRoster {
        if let cached { return cached }
        let r = load()
        cached = r
        return r
    }
}
