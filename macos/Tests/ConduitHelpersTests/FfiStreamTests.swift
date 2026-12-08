import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct FfiStreamTests {
    /// Many producer threads' worth of events, yielded from off the main actor, are handled on
    /// the main actor in exactly the order they were yielded.
    @MainActor @Test func keepsOrderAcrossThreadHop() async {
        let stream = FfiStream<Int>()
        var seen: [Int] = []
        let consumer = stream.consume { seen.append($0) }
        await Task.detached {
            for i in 0..<2_000 { stream.yield(i) }
            stream.finish()
        }.value
        await consumer.value
        #expect(seen == Array(0..<2_000))
    }

    /// `finish` ends the consumer after the events already buffered.
    @MainActor @Test func finishDeliversBufferedThenEnds() async {
        let stream = FfiStream<String>()
        stream.yield("a")
        stream.yield("b")
        stream.finish()
        stream.yield("after finish")
        var seen: [String] = []
        await stream.consume { seen.append($0) }.value
        #expect(seen == ["a", "b"])
    }

    /// `.bufferingNewest(n)` keeps only the newest `n` events while nobody drains (a stalled
    /// main thread drops old pictures instead of queueing them).
    @MainActor @Test func bufferingNewestDropsOldest() async {
        let stream = FfiStream<Int>(bufferingPolicy: .bufferingNewest(2))
        for i in 1...5 { stream.yield(i) }
        stream.finish()
        var seen: [Int] = []
        await stream.consume { seen.append($0) }.value
        #expect(seen == [4, 5])
    }

    /// A cancelled consumer handles nothing more, not even events already buffered.
    @MainActor @Test func cancelledConsumerStops() async {
        let stream = FfiStream<Int>()
        var seen: [Int] = []
        let consumer = stream.consume { seen.append($0) }
        consumer.cancel()
        stream.yield(1)
        stream.yield(2)
        await consumer.value
        #expect(seen.isEmpty)
    }

    /// `FfiSubscription.cancel` calls the Rust-side cancel once and stops the consumer.
    @MainActor @Test func subscriptionCancelStopsBothSides() async {
        let stream = FfiStream<Int>()
        var cancels = 0
        var seen: [Int] = []
        var listener: FfiStream<Int>?
        let sub = FfiSubscription(stream, subscribe: { s in
            listener = s
            return { cancels += 1 }
        }, handle: { seen.append($0) })
        #expect(listener === stream)
        stream.yield(7)
        // Let the consumer drain what was yielded before the cancel.
        for _ in 0..<50 where seen.isEmpty { await Task.yield() }
        sub.cancel()
        sub.cancel()
        stream.yield(8)
        for _ in 0..<10 { await Task.yield() }
        #expect(cancels == 1)
        #expect(seen == [7])
    }
}
