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
        #expect(step(.endsOnThePhone) == .wait && step(.blockedByMacos) == .wait)
        #expect(step(.other) == .tryNow && step(.none) == .tryNow && step(.notThere) == .tryNow)
        #expect(HomeStep.pairAgain.button == "Pair again" && HomeStep.tryNow.button == "Try now")
        #expect(HomeStep.wait.button == nil && HomeStep.pair.button == nil && HomeStep.connect.button == "Connect")
    }

    @Test func whatThePhoneDoesNotAllow() {
        func notices(_ connected: Bool, _ blocked: Bool, _ files: Bool?, _ cable: UsbCableState = .absent) -> [HomeNotice] {
            HomeNotice.all(isConnected: connected, cable: cable, alertsBlocked: blocked, allFilesAccess: files)
        }
        #expect(notices(false, true, false) == [])
        #expect(notices(true, false, nil) == [])
        #expect(notices(true, true, false) == [.alertsOff, .filesOff])
        #expect(notices(true, false, true) == [])
        // Said with and without a connection: over Wi-Fi the cable is still of no use.
        #expect(notices(false, true, false, .several) == [.severalPhones])
        #expect(notices(true, true, nil, .several) == [.severalPhones, .alertsOff])
        #expect(notices(true, false, nil, .other("X")) == [])
        #expect(HomeNotice.severalPhones.explained == nil && HomeNotice.alertsOff.explained == .permissions
            && HomeNotice.filesOff.explained == .permissions)
        #expect(HomeNotice.severalPhones.text.contains("unplug the others or use Wi-Fi"))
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

    @Test func theMirrorComesOnceForEveryOpeningOfTheApp() {
        let start = Date(timeIntervalSince1970: 1_000)
        func ask(_ rule: inout MirrorWhenAppOpens, after s: TimeInterval, wanted: Bool = true, idle: Bool = true, reaches: Bool = true) -> Bool {
            rule.shouldStart(isWanted: wanted, isIdle: idle, scrcpyReachesPhone: reaches, now: start + s)
        }
        var rule = MirrorWhenAppOpens()
        #expect(!ask(&rule, after: 0), "the app has not opened yet")

        rule.appOpened(at: start)
        #expect(!ask(&rule, after: 1, reaches: false), "waits for the phone")
        #expect(ask(&rule, after: 20))
        #expect(!ask(&rule, after: 21), "closed by the user or dropped by the link: it stays closed")

        rule.appOpened(at: start + 30)
        #expect(ask(&rule, after: 31), "opened again")

        rule.appOpened(at: start)
        #expect(!ask(&rule, after: 5, idle: false), "something is on already")
        #expect(!ask(&rule, after: 9), "and closing that does not open the Mirror")

        rule.appOpened(at: start)
        #expect(!ask(&rule, after: 5, wanted: false))
        #expect(!ask(&rule, after: 6), "switching it on counts from the next opening")

        rule.appOpened(at: start)
        #expect(!ask(&rule, after: 100, reaches: false))
        #expect(!ask(&rule, after: MirrorWhenAppOpens.patience), "nobody expects a window minutes later")
    }
}
