import ConduitHelpers
import Foundation
import Testing

/// The home screen watcher, run in a local shell against a fake phone whose state lives in files.
@Suite(.timeLimit(.minutes(1))) struct PhoneFrontScriptTests {
    private final class Phone {
        let dir: URL
        private let process = Process()
        private let input = Pipe()
        private let output = Pipe()

        init(sdk: Int = 34) throws {
            dir = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-front-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let where_ = sdk < 29 ? "windows" : "displays"
            // `logcat` prints a line for each change of the file `events`; the ticker's `sleep` never ends.
            fake = """
            cd '\(dir.path)'
            getprop() { echo \(sdk); }
            cmd() { echo 'Activity #0:'; echo '  priority=0 isDefault=true'; echo '  org.home/.Launcher'; echo '  com.maker.home/com.other.Start'; }
            settings() { cat setting 2>/dev/null || echo null; }
            dumpsys() { case "$*" in power) cat power;; "window \(where_)") cat window;; "window 8b3bf2f") cat flags 2>/dev/null;; trust) cat trust;; *) echo wrong;; esac; }
            logcat() { exec tail -n 0 -f events; }
            input() { echo "input $*" >> did; [ -e wakes ] && cat wakes > trust; }
            wm() { echo "wm $*" >> did; }
            sleep() { [ "$1" = 3 ] && exec /bin/sleep 60; [ -e then ] && cp then window; return 0; }

            """
            try show("org.home/org.home.Launcher")
            try write("events", "")
        }
        private let fake: String

        /// In one piece: the script may look at any moment, and an empty "power" reads as asleep.
        func write(_ file: String, _ text: String) throws { try text.write(to: dir.appendingPathComponent(file), atomically: true, encoding: .utf8) }
        func read(_ file: String) -> String { (try? String(contentsOf: dir.appendingPathComponent(file), encoding: .utf8)) ?? "" }
        /// `extra`: what vivo prints behind the name.
        func window(_ name: String?, extra: String = "", display: Int = 0) -> String {
            "  Display: mDisplayId=\(display) (organized)\n  mCurrentFocus=" + (name.map { "Window{8b3bf2f u0 \($0)\(extra)}" } ?? "null") + "\n"
        }
        func show(_ name: String?, awake: Bool = true, reason: String? = "power_button") throws {
            try write("window", window(name))
            try write("power", "  mWakefulness=\(awake ? "Awake" : "Asleep")\n" + (reason.map { "  mLastSleepReason=\($0)\n" } ?? ""))
        }
        /// Something changed: Android writes a few events.
        func event() throws {
            let h = try FileHandle(forWritingTo: dir.appendingPathComponent("events"))
            try h.seekToEnd()
            try h.write(contentsOf: Data("[Focus entering]\n[Focus leaving]\n".utf8))
            try h.close()
        }
        func start(_ command: [String]) throws {
            process.executableURL = URL(fileURLWithPath: "/bin/sh")
            process.arguments = ["-c", fake + command.joined(separator: " ")]
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            try process.run()
        }
        func line() -> PhoneFront? {
            var line = Data()
            while let byte = try? output.fileHandleForReading.read(upToCount: 1), byte != Data("\n".utf8) { line += byte }
            return PhoneFront.parse(line: String(decoding: line, as: UTF8.self))
        }
        func disconnect() { try? input.fileHandleForWriting.close() }
        func rest() -> String {
            let data = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            return String(decoding: data, as: UTF8.self).trimmingCharacters(in: .newlines)
        }
        func run(_ command: [String]) throws -> String {
            try start(command)
            return rest()
        }
        deinit {
            disconnect()
            if process.isRunning { process.terminate() }
            try? FileManager.default.removeItem(at: dir)
        }
    }

    @Test(arguments: [28, 29, 36]) func itTellsEachChangeOnce(sdk: Int) throws {
        let phone = try Phone(sdk: sdk)
        try phone.start(PhoneShellCommand.watchFront)
        #expect(phone.line() == .home)
        try phone.show("org.video/org.video.Main")
        try phone.event()
        #expect(phone.line() == .other)
        try phone.event() // nothing new
        try phone.show("com.maker.home/com.other.Start") // the other home screen
        try phone.event()
        #expect(phone.line() == .home)
        try phone.show("NotificationShade")
        try phone.event()
        #expect(phone.line() == .other)
        try phone.show("NotificationShade", awake: false)
        try phone.event()
        #expect(phone.line() == .asleep)
        phone.disconnect()
        #expect(phone.rest().isEmpty)
    }

    @Test func whoPutItToSleep() throws {
        for (reason, want) in [("application", PhoneFront.lockedByHome), ("accessibility", .lockedByHome), ("device_admin", .lockedByHome),
                               ("power_button", .asleep), ("timeout", .asleep), (nil, .asleep)] {
            let phone = try Phone()
            try phone.start(PhoneShellCommand.watchFront)
            #expect(phone.line() == .home)
            try phone.show(nil, awake: false, reason: reason)
            try phone.event()
            #expect(phone.line() == want, "\(reason ?? "Android 9")")
            try phone.event() // still asleep
            try phone.show("org.home/org.home.Launcher")
            try phone.event()
            #expect(phone.line() == .home)
        }
        // An app that locks the phone is none of the home screen's doing.
        let phone = try Phone()
        try phone.show("org.locker/org.locker.Main")
        try phone.start(PhoneShellCommand.watchFront)
        #expect(phone.line() == .other)
        try phone.show(nil, awake: false, reason: "application")
        try phone.event()
        #expect(phone.line() == .asleep)
    }

    @Test func onlyTheHomeScreenOfThePhonesOwnDisplay() throws {
        func front(_ window: (Phone) -> String) throws -> PhoneFront? {
            let phone = try Phone()
            try phone.write("window", window(phone))
            try phone.start(PhoneShellCommand.watchFront)
            return phone.line()
        }
        let home = "org.home/org.home.Launcher", app = "org.video/org.video.Main"
        #expect(try front { $0.window(home, extra: " type=1 ") } == .home, "as vivo prints it")
        #expect(try front { $0.window(app, display: 42) + $0.window(home) } == .home)
        #expect(try front { $0.window(home, display: 42) + $0.window(app) } == .other)
        #expect(try front { $0.window(home) + $0.window(app, display: 10) } == .home)
        #expect(try front { $0.window("org.home/org.home.LauncherSettings") } == .other)
        #expect(try front { $0.window("org.home/org.home.Launch") } == .other)
        #expect(try front { $0.window(nil) } == .other)
    }

    /// As Android prints it, from 9 to 17. Up to 11 the Mirror shows such a page.
    @Test(arguments: [28, 30, 31, 37]) func aPageThatHidesItsPicture(sdk: Int) throws {
        func flags(_ fl: String) -> String { "  Window #0 Window{8b3bf2f u0 x}:\n    mAttrs={(0,0)(fillxfill) ty=BASE_APPLICATION\n      fl=\(fl)\n      pfl=USE_BLAST SECURE}\n" }
        let phone = try Phone(sdk: sdk)
        try phone.show("org.bank/org.bank.Main")
        try phone.write("flags", flags("LAYOUT_IN_SCREEN SECURE SPLIT_TOUCH"))
        try phone.start(PhoneShellCommand.watchFront)
        #expect(phone.line() == (sdk < 31 ? .other : .hidden))
        guard sdk >= 31 else { return }
        for (fl, want) in [("LAYOUT_IN_SCREEN SPLIT_TOUCH", PhoneFront.other), ("SECURE", .hidden), ("INSECURE SECURE_X", .other), ("SPLIT_TOUCH SECURE}", .hidden)] {
            try phone.write("flags", flags(fl))
            try phone.event()
            #expect(phone.line() == want, "\(fl)")
        }
        // The home screen and the shade are no such pages.
        try phone.show("org.home/org.home.Launcher")
        try phone.event()
        #expect(phone.line() == .home)
        try phone.show("NotificationShade")
        try phone.event()
        #expect(phone.line() == .other)
    }

    /// The lock screen's window has no app's name, and none at all right after a restart.
    @Test(arguments: ["NotificationShade", "StatusBar", nil]) func theLockScreenWantsAPin(window: String?) throws {
        let mine = { (locked: Int) in " User \"Owner\" (id=0, flags=0x13) (current): trustState=UNTRUSTED, deviceLocked=\(locked)\n" }
        let phone = try Phone()
        try phone.show(window)
        try phone.write("trust", mine(1))
        try phone.start(PhoneShellCommand.watchFront)
        #expect(phone.line() == .asksForPin)
        // The camera opened over it.
        try phone.show("org.camera/org.camera.Main")
        try phone.event()
        #expect(phone.line() == .other)
        try phone.show(window)
        try phone.event()
        #expect(phone.line() == .asksForPin)
        // Open, with the shade over the home screen or none for a moment.
        try phone.write("trust", mine(0) + " User \"Work\" (id=10): deviceLocked=1\n")
        try phone.show("NotificationShade")
        try phone.event()
        #expect(phone.line() == .other)
    }

    /// Between two windows none has the focus: that is no news.
    @Test func noFocusForAMoment() throws {
        let phone = try Phone()
        try phone.start(PhoneShellCommand.watchFront)
        #expect(phone.line() == .home)
        try phone.show(nil)
        try phone.event()
        Thread.sleep(forTimeInterval: 0.3)
        try phone.show(nil, awake: false, reason: "application")
        try phone.event()
        #expect(phone.line() == .lockedByHome)
    }

    @Test func aDoubleClickCountsOnlyWhereItOpenedNothing() throws {
        func home(_ prepare: (Phone) throws -> Void) throws -> Bool {
            let phone = try Phone()
            try prepare(phone)
            return GlassEvent.isHome(answer: try phone.run(PhoneShellCommand.homeInFront))
        }
        #expect(try home { _ in })
        #expect(try !home { try $0.show("org.video/org.video.Main") })
        #expect(try !home { try $0.write("then", $0.window("org.video/org.video.Main")) }, "it opened an app")
        #expect(try !home { try $0.show("org.home/org.home.Launcher", awake: false) })
        #expect(try home { try $0.write("setting", "0\n") }, "vivo's, held")
        #expect(try !home { try $0.write("setting", "1\n") }, "vivo's launcher is locking the phone")
    }

    @Test func aLockIsUndoneOnlyWithoutAPin() throws {
        func user(locked: Bool) -> String {
            " User \"Work\" (id=10, flags=0x1030): trusted=0, deviceLocked=1\n User \"Owner\" (id=0, flags=0x13) (current): trusted=0, deviceLocked=\(locked ? 1 : 0), strongAuthRequired=0x0\n"
        }
        let open = try Phone()
        try open.write("trust", user(locked: false))
        #expect(PhoneFront.isOpenAgain(answer: try open.run(PhoneShellCommand.undoHomeLock)))
        #expect(open.read("did") == "input keyevent 224\nwm dismiss-keyguard\n")
        let pin = try Phone()
        try pin.write("trust", user(locked: true))
        #expect(try pin.run(PhoneShellCommand.undoHomeLock).isEmpty)
        #expect(pin.read("did").isEmpty, "it stays asleep")
        let late = try Phone()
        try late.write("trust", user(locked: false))
        try late.write("wakes", user(locked: true))
        #expect(try late.run(PhoneShellCommand.undoHomeLock).isEmpty)
    }

    @Test func whatTheClientReads() {
        #expect([PhoneFront.home, .other, .hidden, .asleep, .lockedByHome].map { String(UnicodeScalar($0.mark)) } == ["H", "-", "-", "S", "S"])
        #expect(PhoneFront.parse(line: "HOMER") == nil)
    }
}

@MainActor @Suite(.timeLimit(.minutes(1))) struct PhoneFrontWatchTests {
    @MainActor private final class Stream: DoubleTapWatcher {
        let serial: String, line: @MainActor (String) -> Void, exit: @MainActor () -> Void
        var closed = false
        init(_ serial: String, _ line: @escaping @MainActor (String) -> Void, _ exit: @escaping @MainActor () -> Void) {
            (self.serial, self.line, self.exit) = (serial, line, exit)
        }
        func close() { closed = true }
    }

    private func settle() async { for _ in 0..<20 { await Task.yield() } }

    @Test func itFollowsOnePhoneAndForgetsWhatItKnew() async {
        var streams: [Stream] = [], pauses: [Duration] = [], heard: [PhoneFront?] = []
        let watch = PhoneFrontWatch(open: { serial, command, line, exit in
            #expect(command == PhoneShellCommand.watchFront)
            let s = Stream(serial, line, exit)
            streams.append(s)
            return s
        }, pause: { pauses.append($0) })
        watch.onChange = { heard.append($0) }
        watch.follow("usb")
        watch.follow("usb")
        await settle()
        #expect(streams.count == 1)
        streams[0].line("HOME")
        streams[0].line("HOME")
        streams[0].line("something else")
        #expect(watch.front == .home)
        // The link drops: nothing is known until the next one answers.
        streams[0].exit()
        #expect(watch.front == nil)
        await settle()
        #expect(streams.count == 2 && pauses == [.seconds(1)])
        streams[0].line("HOME")
        #expect(watch.front == nil, "an old one")
        streams[1].line("AWAY")
        watch.follow("wifi")
        #expect(streams[1].closed && watch.front == nil)
        await settle()
        #expect(streams.last?.serial == "wifi")
        streams[2].line("ASLEEP")
        watch.follow(nil)
        #expect(streams[2].closed && watch.front == nil)
        streams[2].exit()
        await settle()
        #expect(streams.count == 3, "ended for good")
        #expect(heard == [.home, nil, .other, nil, .asleep, nil])
    }

    @Test func aPhoneThatCannotBeWatchedIsAskedLessAndLess() async {
        var tries = 0, pauses: [Duration] = []
        let watch = PhoneFrontWatch(open: { _, _, _, _ in
            tries += 1
            return nil
        }, pause: { pauses.append($0); if pauses.count == 7 { await withCheckedContinuation { (_: CheckedContinuation<Void, Never>) in } } })
        watch.follow("usb")
        for _ in 0..<20 { await settle() }
        #expect(tries == 7)
        #expect(pauses == [1, 2, 5, 15, 30, 30, 30].map { Duration.seconds($0) })
    }
}
