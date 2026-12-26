import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct PhoneRosterStoreTests {
    private final class Saved: @unchecked Sendable {
        private let lock = NSLock()
        private var list: [PhoneRoster] = []
        var all: [PhoneRoster] { lock.withLock { list } }
        func add(_ r: PhoneRoster) { lock.withLock { list.append(r) } }
    }

    /// The freeze of 2026-12-25: saving wakes SwiftUI, which waits for a page that reads the list.
    /// Here the save itself waits until another thread has read the list and changed it.
    @Test func theListCanBeReadAndChangedWhileItIsBeingSaved() {
        let reached = DispatchSemaphore(value: 0)
        let pageDone = DispatchSemaphore(value: 0)
        let saves = Saved()
        let store = PhoneRosterStore(load: { PhoneRoster() }, save: { r in
            reached.signal()
            if pageDone.wait(timeout: .now() + 5) == .success { saves.add(r) }
            pageDone.signal()
        })
        store.update { _ = $0.paired(peerId: "vivo", name: "V2437", usbSerial: nil, lanHost: nil, inUse: true) }
        #expect(reached.wait(timeout: .now() + 5) == .success)
        Thread.detachNewThread {
            _ = store.roster
            store.update { $0.seen("vivo", at: Date(timeIntervalSince1970: 1)) }
            pageDone.signal()
        }
        // The change was queued before the first save could end, so the second wait covers it.
        store.flush()
        store.flush()
        #expect(saves.all.count == 2, "the first save got through while the list was in use, then the second")
        #expect(saves.all.last == store.roster)
    }

    @Test func savesOnlyChangesAndTheNewestLast() {
        let saves = Saved()
        let store = PhoneRosterStore(load: { PhoneRoster() }, save: { saves.add($0) })
        store.update { _ in }
        store.flush()
        #expect(saves.all.isEmpty)
        DispatchQueue.concurrentPerform(iterations: 50) { i in
            store.update { _ = $0.paired(peerId: "p\(i)", name: "P", usbSerial: nil, lanHost: nil, inUse: false) }
        }
        store.flush()
        #expect(store.roster.phones.count == 50)
        #expect(saves.all.last == store.roster)
    }
}
