import ConduitHelpers
import Foundation
import Testing

/// Who holds vivo's double-tap setting, against a fake phone that can crash, vanish or be swapped.
@MainActor @Suite(.timeLimit(.minutes(1))) struct DoubleTapTakeoverTests {
    @MainActor final class FakePhone {
        var setting = "1"
        var serialNo = "ABC123"
        var adbSerial = "usb"
        var reachable = true
        /// The phone-side watcher dies without giving the setting back (killed, rebooted).
        var watcherCleansUp = true
        var refuses = false
        /// The watcher's `HELD` waits for `FakeStream.answer`.
        var answersLate = false
        /// A closed watcher ends only when the test calls `end()`.
        var endsLate = false
        /// The phone answers, but does not take the setting back.
        var refusesGiveBack = false
        /// adb cannot be launched this many times.
        var failedLaunches = 0
        var opened = 0
        var mostOpen = 0
        var log: [String] = []
        fileprivate var streams: [FakeStream] = []

        func run(_ serial: String, _ command: [String]) throws -> String {
            guard reachable, serial == adbSerial else { throw PhoneShellCommand.Failure.invalidArgument("offline") }
            if command == PhoneShellCommand.readDoubleTap { return "\(serialNo)\n\(setting)\n" }
            if try command == PhoneShellCommand.giveBackDoubleTap(serialNo: serialNo) {
                log.append("give back")
                if refusesGiveBack { throw PhoneShellCommand.Failure.invalidArgument("refused") }
                setting = "1"
                return ""
            }
            throw PhoneShellCommand.Failure.invalidArgument("unexpected")
        }

        func open(_ serial: String, _ command: [String], onLine: @escaping @MainActor (String) -> Void,
                  onExit: @escaping @MainActor () -> Void) -> DoubleTapWatcher? {
            guard serial == adbSerial, (try? command == PhoneShellCommand.holdDoubleTap(serialNo: serialNo)) == true else { return nil }
            if failedLaunches > 0 { failedLaunches -= 1; return nil }
            opened += 1
            let s = FakeStream(phone: self, onLine: onLine, onExit: onExit)
            streams.append(s)
            mostOpen = max(mostOpen, streams.count)
            Task { @MainActor in
                guard self.reachable else { return s.end() }
                if self.refuses { onLine("Error: another phone"); return s.end() }
                if !self.answersLate { s.answer() }
            }
            return s
        }

        /// The link drops: every watcher ends, and the phone puts the setting back by itself.
        func dropLink() {
            reachable = false
            streams.forEach { $0.end() }
        }
    }

    @MainActor final class FakeStream: DoubleTapWatcher {
        private weak var phone: FakePhone?
        private let onExit: @MainActor () -> Void
        let onLine: @MainActor (String) -> Void
        private var ended = false
        init(phone: FakePhone, onLine: @escaping @MainActor (String) -> Void, onExit: @escaping @MainActor () -> Void) {
            self.phone = phone
            self.onLine = onLine
            self.onExit = onExit
        }
        func answer() {
            phone?.setting = "0"
            onLine("HELD")
        }
        private(set) var closed = false
        func close() {
            closed = true
            if phone?.endsLate != true { Task { @MainActor in self.end() } }
        }
        func end() {
            guard !ended else { return }
            ended = true
            if phone?.watcherCleansUp == true { phone?.setting = "1" }
            phone?.streams.removeAll { $0 === self }
            onExit()
        }
    }

    @MainActor final class Box {
        var record: [String] = []
        var events: [GlassEvent] = []
        var pauses: [Duration] = []
        /// Later pauses never end, so a loop of retries stops there.
        var mostPauses = Int.max
        var clock = ContinuousClock.now
    }

    private func make(_ phone: FakePhone, _ box: Box) -> DoubleTapTakeover {
        let t = DoubleTapTakeover(
            run: { try phone.run($0, $1) },
            open: { await Task.yield(); return phone.open($0, $1, onLine: $2, onExit: $3) },
            current: { phone.reachable ? phone.adbSerial : nil },
            load: { box.record }, save: { box.record = $0 },
            pause: { box.pauses.append($0); try? await Task.sleep(for: box.pauses.count < box.mostPauses ? .milliseconds(5) : .seconds(600)) },
            now: { box.clock })
        t.onEvent = { box.events.append($0) }
        return t
    }

    private func until(_ what: String, _ done: () -> Bool) async {
        for _ in 0..<400 where !done() { try? await Task.sleep(for: .milliseconds(5)) }
        #expect(done(), "\(what)")
    }

    @Test func theMirrorHoldsItAndGivesItBack() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        #expect(phone.setting == "0" && box.record == ["ABC123"])
        phone.streams.first?.onLine("TAP2")
        phone.streams.first?.onLine("something else")
        #expect(box.events == [.doubleTap])
        t.hold(on: nil)
        #expect(!t.isHeld)
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1" && phone.streams.isEmpty)
    }

    // The user keeps vivo's gesture off: it is theirs, and nothing is recorded or changed.
    @Test func aSettingThatIsOffIsLeftAlone() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.setting = "0"
        t.hold(on: "usb")
        await t.waitUntilIdle()
        #expect(phone.opened == 0 && box.record.isEmpty && !t.isHeld)
        t.hold(on: nil)
        await t.waitUntilIdle()
        #expect(phone.setting == "0")
    }

    // Conduit crashed and the phone could not clean up: 0 is Conduit's own, not the user's choice.
    @Test func aLeftoverIsNotTakenForTheUsersChoice() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.setting = "0"
        box.record = ["ABC123"]
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1")
    }

    @Test func aLeftoverIsPutBackOnTheNextConnection() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.setting = "0"
        phone.reachable = false
        box.record = ["ABC123"]
        t.recover()
        await t.waitUntilIdle()
        #expect(box.record == ["ABC123"] && phone.log.isEmpty)
        phone.reachable = true
        t.recover()
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1")
    }

    // The mirror dies with the link. The phone cleans up; the record is checked on reconnect, over
    // whatever route the phone comes back on.
    @Test func aLostLinkIsSettledOnReconnect() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        phone.watcherCleansUp = false
        phone.dropLink()
        t.hold(on: nil)
        await t.waitUntilIdle()
        #expect(box.record == ["ABC123"] && phone.setting == "0")
        phone.reachable = true
        phone.adbSerial = "bridge"
        t.recover()
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1")
    }

    @Test func anotherPhoneDoesNotClearTheRecord() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.serialNo = "OTHER1"
        phone.setting = "0"
        box.record = ["ABC123"]
        t.recover()
        await t.waitUntilIdle()
        #expect(box.record == ["ABC123"] && phone.setting == "0" && phone.log.isEmpty)
    }

    @Test func aWatcherThatDiesIsStartedAgainWhileTheMirrorRuns() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        phone.streams.first?.end()
        #expect(!t.isHeld)
        await until("held again") { t.isHeld }
        #expect(phone.opened == 2 && phone.setting == "0")
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1" && phone.opened == 2)
    }

    // The first read times out, then adb does not start: a busy link when the mirror opens.
    @Test func aWatcherThatCannotStartIsTriedAgain() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.reachable = false
        phone.failedLaunches = 1
        t.hold(on: "usb")
        await until("tried once") { box.pauses.count == 1 }
        phone.reachable = true
        await until("held") { t.isHeld }
        #expect(box.pauses.prefix(2) == [.seconds(1), .seconds(2)] && phone.opened == 1)
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
    }

    @Test func triesGetFurtherApart() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.reachable = false
        box.mostPauses = 6
        t.hold(on: "usb")
        await until("six tries") { box.pauses.count == 6 }
        #expect(box.pauses == [1, 2, 5, 15, 30, 30].map { .seconds($0) })
    }

    // Hours into a mirror one lost watcher is a fresh start, but one that ends at once every time
    // must not flip the user's setting every second.
    @Test func onlyAHealthyWatcherStartsTheDelaysOver() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        t.hold(on: "usb")
        for n in 1...3 {
            await until("held") { t.isHeld }
            phone.streams.first?.end()
            await until("tried again") { box.pauses.count == n }
        }
        #expect(box.pauses == [.seconds(1), .seconds(2), .seconds(5)])
        await until("held") { t.isHeld }
        box.clock += .seconds(31)
        phone.streams.first?.end()
        await until("tried again") { box.pauses.count == 4 }
        #expect(box.pauses.last == .seconds(1))
        await until("held") { t.isHeld }
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
    }

    // The phone did not take it back: the record is all that is left of the user's setting.
    @Test func aFailedGiveBackKeepsTheRecord() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.setting = "0"
        phone.refusesGiveBack = true
        box.record = ["ABC123"]
        box.mostPauses = 1
        t.recover()
        await until("asked") { box.pauses.count == 1 }
        #expect(phone.log == ["give back"] && box.record == ["ABC123"] && phone.setting == "0")
        // The next mirror takes it over instead of believing the user wants it off.
        phone.refusesGiveBack = false
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
        #expect(phone.setting == "1")
    }

    @Test func aRefusalIsNotRetried() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.refuses = true
        t.hold(on: "usb")
        await until("given up") { phone.opened == 1 && phone.streams.isEmpty && box.record.isEmpty }
        try? await Task.sleep(for: .milliseconds(60))
        #expect(phone.opened == 1 && !t.isHeld && phone.setting == "1")
    }

    // Quick stop and start: the last word wins and two watchers never overlap.
    @Test func quickChangesEndWhereTheLastOneSaid() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        for _ in 0..<5 { t.hold(on: "usb"); await Task.yield(); t.hold(on: nil); await Task.yield() }
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        await t.waitUntilIdle()
        #expect(phone.setting == "0" && phone.mostOpen == 1)
        for _ in 0..<5 { t.hold(on: nil); await Task.yield(); t.hold(on: "usb"); await Task.yield() }
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty && phone.streams.isEmpty }
        await t.waitUntilIdle()
        #expect(phone.setting == "1" && phone.mostOpen == 1 && !t.isHeld)
    }

    // The old watcher may be between "am I still the owner?" and its write.
    @Test func aNewWatcherWaitsForTheOldOneToEnd() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.endsLate = true
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        let old = phone.streams[0]
        t.hold(on: nil)
        await until("closed") { old.closed }
        t.hold(on: "usb")
        try? await Task.sleep(for: .milliseconds(60))
        #expect(phone.opened == 1 && phone.log.isEmpty && !t.isHeld)
        old.end()
        await until("held again") { t.isHeld }
        #expect(phone.opened == 2 && phone.setting == "0")
        phone.endsLate = false
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
    }

    @Test func quittingClosesItAndStartsNothing() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        let stream = phone.streams[0]
        t.closeNow()
        #expect(stream.closed && !t.isHeld)
        await until("ended") { phone.streams.isEmpty }
        await t.waitUntilIdle()
        #expect(phone.opened == 1 && phone.setting == "1" && box.pauses.isEmpty)
    }

    // Off and on again before the queue got to it: the running watcher simply carries on, and what
    // it said in between still counts.
    @Test func aBlinkKeepsTheRunningWatcher() async {
        let phone = FakePhone(), box = Box(), t = make(phone, box)
        phone.answersLate = true
        t.hold(on: "usb")
        await until("opened") { phone.opened == 1 }
        t.hold(on: nil)
        phone.streams.first?.answer()
        #expect(!t.isHeld)
        t.hold(on: "usb")
        await t.waitUntilIdle()
        #expect(t.isHeld && phone.opened == 1 && phone.setting == "0")
        // The same once it already holds the setting.
        t.hold(on: nil)
        t.hold(on: "usb")
        await t.waitUntilIdle()
        #expect(t.isHeld && phone.opened == 1)
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
    }

    @Test func theRecordIsWrittenBeforeThePhoneIsTouched() async {
        let phone = FakePhone(), box = Box()
        var recordAtOpen: [String]?
        let t = DoubleTapTakeover(
            run: { try phone.run($0, $1) },
            open: { recordAtOpen = box.record; return phone.open($0, $1, onLine: $2, onExit: $3) },
            current: { phone.adbSerial }, load: { box.record }, save: { box.record = $0 }, pause: { _ in })
        t.hold(on: "usb")
        await until("held") { t.isHeld }
        #expect(recordAtOpen == ["ABC123"])
        t.hold(on: nil)
        await until("given back") { box.record.isEmpty }
    }
}
