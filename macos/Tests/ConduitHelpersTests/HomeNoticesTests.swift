import Foundation
import Testing
@testable import ConduitHelpers

/// Port of the Linux app's `next_step` and `notices` rules.
@Suite struct HomeNoticesTests {
    private func step(_ trouble: HomeStep.Trouble, connected: Bool = false, paired: Bool? = true, phones: Int = 1,
                      stopped: Bool = false) -> HomeStep {
        HomeStep.next(isConnected: connected, isPaired: paired, pairedPhones: phones, isStopped: stopped, trouble: trouble)
    }

    @Test func theStepThatHelps() {
        #expect(step(.other, connected: true) == .wait)
        #expect(step(.other, paired: nil) == .wait, "not known yet")
        #expect(step(.none, paired: false) == .pair)
        #expect(step(.keyRefused) == .pairAgain && step(.keyRefused, stopped: true) == .pairAgain)
        // The "no" can be another phone's.
        #expect(step(.keyRefused, phones: 2) == .tryNow)
        #expect(step(.other, stopped: true) == .connect)
        #expect(step(.none) == .wait && step(.endsOnThePhone) == .wait && step(.blockedByMacos) == .wait)
        #expect(step(.other) == .tryNow)
        #expect(HomeStep.pairAgain.button == "Pair again" && HomeStep.tryNow.button == "Try now")
        #expect(HomeStep.wait.button == nil && HomeStep.pair.button == nil && HomeStep.connect.button == nil)
    }

    @Test func whatThePhoneDoesNotAllow() {
        #expect(HomeNotice.all(isConnected: false, alertsBlocked: true, allFilesAccess: false) == [])
        #expect(HomeNotice.all(isConnected: true, alertsBlocked: false, allFilesAccess: nil) == [])
        #expect(HomeNotice.all(isConnected: true, alertsBlocked: true, allFilesAccess: false) == [.alertsOff, .filesOff])
        #expect(HomeNotice.all(isConnected: true, alertsBlocked: false, allFilesAccess: true) == [])
    }
}

@Suite struct ScreenRecordingTests {
    private func start(_ mirror: ScreenRecordingStart.Mirror, reachable: Bool = true) -> ScreenRecordingStart {
        .decide(mirror, scrcpyReachesPhone: reachable)
    }

    private func isRefused(_ s: ScreenRecordingStart) -> Bool {
        if case .refused = s { return true }
        return false
    }

    @Test func whenARecordingCanBegin() {
        #expect(start(.closed) == .open)
        #expect(start(.closed, reachable: false) == .refused(ScreenRecordingStart.needsScrcpy))
        #expect(start(.open(ownDisplay: false)) == .reopen)
        #expect(isRefused(start(.open(ownDisplay: true))) && isRefused(start(.busy)) && isRefused(start(.withoutScrcpy)))
    }

    @Test func aFileIsOnlyFineWhenItWasFinished() {
        func verdict(_ name: String = "a.mp4", _ bytes: UInt64 = 10, _ duration: TimeInterval? = 3, _ status: Int32 = 0) -> RecordingVerdict {
            RecordingVerdict(name: name, bytes: bytes, duration: duration, status: status, message: nil)
        }
        #expect(verdict().isKept && verdict().note == nil)
        #expect(!verdict("a.mp4", 0).isKept && verdict("a.mp4", 0).note == "Nothing was recorded.")
        #expect(verdict("a.mp4", 0, nil, 1).note == "Nothing was recorded. scrcpy stopped: exit status 1")
        #expect(verdict("a.mp4", 10, nil).note?.contains("may be incomplete") == true)
        #expect(verdict("a.mkv", 10, nil).note == nil, "nothing here can read an MKV's length")
        #expect(verdict("a.mkv", 10, nil, SIGKILL).note?.contains("may be incomplete") == true)
        #expect(verdict("a.mp4", 10, 3, 2).note?.hasPrefix("Recording saved, but") == true)
    }

    @Test func namesAreTheCamerasWithAnotherStart() throws {
        let utc = try #require(TimeZone(identifier: "UTC"))
        let date = Date(timeIntervalSince1970: 1_764_828_930)
        let name = CameraRecordingPlanner.fileName(for: date, format: .mkv, prefix: ScreenRecordingStart.filePrefix, timeZone: utc) { _ in false }
        #expect(name == "Conduit-Screen-2025-12-04-061530.mkv")
        let second = CameraRecordingPlanner.fileName(for: date, format: .mp4, prefix: ScreenRecordingStart.filePrefix, timeZone: utc) { !$0.contains("-2.") }
        #expect(second == "Conduit-Screen-2025-12-04-061530-2.mp4")
        #expect(CameraRecordingPlanner.fileName(for: date, format: .mp4, timeZone: utc) { _ in false } == "Conduit-Camera-2025-12-04-061530.mp4")
    }

    @Test func theMirrorStartsByItselfOnlyWhenItWasAskedTo() {
        #expect(MirrorAutostart.shouldStart(isWanted: true, isIdle: true, scrcpyReachesPhone: true))
        #expect(!MirrorAutostart.shouldStart(isWanted: false, isIdle: true, scrcpyReachesPhone: true))
        #expect(!MirrorAutostart.shouldStart(isWanted: true, isIdle: false, scrcpyReachesPhone: true))
        #expect(!MirrorAutostart.shouldStart(isWanted: true, isIdle: true, scrcpyReachesPhone: false))
    }
}
