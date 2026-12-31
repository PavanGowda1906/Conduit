import Testing
@testable import ConduitHelpers
@testable import ConduitScrcpy

/// The same cases as in `continue_here.rs`.
@Suite struct ContinueHereTests {
    /// As simulated phones print it: Android 12 and later, topmost first.
    private let newer = """
    RootTask id=199 bounds=[0,0][1080,2340] displayId=0 userId=0
    mWindowingMode=fullscreen
    mActivityType=standard
      taskId=199: com.example.notes/com.example.notes.EditActivity
    RootTask id=1 bounds=[0,0][1080,2340] displayId=0 userId=0
    mWindowingMode=fullscreen
    mActivityType=home
      taskId=7: com.example.launcher/com.example.launcher.Launcher
    """
    /// Android 10 and 11.
    private let older = """
    Stack id=66 bounds=[0,0][1080,2340] displayId=0 userId=0
    mWindowingMode=fullscreen
    mActivityType=standard
      taskId=67: com.example.notes/.EditActivity
    Stack id=0 bounds=[0,0][1080,2340] displayId=0 userId=0
    mWindowingMode=fullscreen
    mActivityType=home
      taskId=5: com.example.launcher/.Launcher
    """

    private func said(_ front: String, locked: Bool = false, _ apps: String) -> String {
        "\(front)\n\(ContinueHere.lockMark)\ndeviceLocked=\(locked ? 1 : 0)\n\(ContinueHere.listMark)\n\(apps)\n"
    }

    @Test func theAppInFrontIsFoundOnEveryAndroid() {
        #expect(ContinueHere.appInFront(said("AWAY", newer)) == .success(.init(package: "com.example.notes", taskId: 199, rootTaskId: 199)))
        #expect(ContinueHere.appInFront(said("AWAY", older)) == .success(.init(package: "com.example.notes", taskId: 67, rootTaskId: 66)))
    }

    @Test func aPhoneThatOnlySleepsIsNoObstacleALockedOneIs() {
        #expect((try? ContinueHere.appInFront(said("ASLEEP", newer)).get())?.package == "com.example.notes")
        #expect(ContinueHere.appInFront(said("ASLEEP", locked: true, newer)) == .failure(.locked))
        #expect(ContinueHere.appInFront(said("LOCKED", newer)) == .failure(.locked))
    }

    @Test func theHomeScreenIsNoApp() {
        #expect(ContinueHere.appInFront(said("HOME", newer)) == .failure(.nothingOpen))
        let home = "RootTask id=1 displayId=0\nmWindowingMode=fullscreen\nmActivityType=home\n  taskId=7: com.example.launcher/.Launcher"
        #expect(ContinueHere.appInFront(said("ASLEEP", home)) == .failure(.nothingOpen))
        let recents = home.replacingOccurrences(of: "=home", with: "=recents")
        #expect(ContinueHere.appInFront(said("AWAY", recents)) == .failure(.nothingOpen))
    }

    @Test func appsThatShareTheScreenAreLeftAlone() {
        let split = """
        RootTask id=5 displayId=0
        mWindowingMode=fullscreen
        mActivityType=standard
          taskId=8: com.example.notes/.EditActivity
          taskId=9: com.example.maps/.MapActivity
        """
        #expect(ContinueHere.appInFront(said("AWAY", split)) == .failure(.sharesScreen))
        for mode in ["split-screen-primary", "multi-window", "freeform"] {
            let shared = newer.replacingOccurrences(of: "mWindowingMode=fullscreen\nmActivityType=standard", with: "mWindowingMode=\(mode)\nmActivityType=standard")
            #expect(ContinueHere.appInFront(said("AWAY", shared)) == .failure(.sharesScreen), "\(mode)")
        }
    }

    @Test func aFloatingVideoIsNotTheAppInFront() {
        let video = "RootTask id=300 displayId=0\nmWindowingMode=pinned\nmActivityType=standard\n  taskId=300: com.example.video/.Player\n"
        #expect((try? ContinueHere.appInFront(said("AWAY", video + newer)).get())?.package == "com.example.notes")
    }

    @Test func appsOnOtherDisplaysAreNotMeant() {
        let elsewhere = "RootTask id=400 displayId=3\nmWindowingMode=fullscreen\nmActivityType=standard\n  taskId=400: com.example.maps/.MapActivity\n"
        #expect((try? ContinueHere.appInFront(said("AWAY", elsewhere + newer)).get())?.package == "com.example.notes")
        #expect(ContinueHere.appInFront(said("AWAY", elsewhere)) == .failure(.nothingOpen))
    }

    @Test func whatHidesItselfAndConduitStayThere() {
        #expect(ContinueHere.appInFront(said("HIDDEN", newer)) == .failure(.hidesItself))
        let own = newer.replacingOccurrences(of: "com.example.notes", with: ContinueHere.companion)
        #expect(ContinueHere.appInFront(said("AWAY", own)) == .failure(.conduit))
    }

    @Test func anAnswerThatIsNoneMovesNothing() {
        for broken in ["", "AWAY\n", newer, said("AWAY", ""), "AWAY\n\(ContinueHere.listMark)\n\(newer)\n\(ContinueHere.lockMark)"] {
            #expect(ContinueHere.appInFront(broken) == .failure(.unreadable))
        }
        let odd = newer.replacingOccurrences(of: "com.example.notes/com.example.notes.EditActivity", with: "a;reboot/.X")
        #expect(ContinueHere.appInFront(said("AWAY", odd)) == .failure(.unreadable))
    }

    @Test func whereItArrivedIsReadFromThePhone() {
        let there = newer.replacingOccurrences(of: "id=199 bounds=[0,0][1080,2340] displayId=0", with: "id=199 bounds=[0,0][1080,2340] displayId=4")
        #expect(ContinueHere.arrival(ofTask: 199, on: 4, in: there) == .here)
        #expect(ContinueHere.arrival(ofTask: 199, on: 4, in: newer) == .stayed)
        #expect(ContinueHere.arrival(ofTask: 200, on: 4, in: newer) == .ended)
        #expect(ContinueHere.arrival(ofTask: 199, on: 4, in: "") == nil, "no answer is no news")
    }

    @Test func theCommandsNameOnlyNumbers() throws {
        #expect(try PhoneShellCommand.move(rootTaskId: 199, toDisplay: 4) == ["cmd", "activity", "display", "move-stack", "199", "4"])
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.move(rootTaskId: 0, toDisplay: 4) }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.move(rootTaskId: 5, toDisplay: -1) }
        #expect(PhoneShellCommand.appInFront[0].hasSuffix(PhoneShellCommand.openApps[0]))
    }

    @Test func everyAnswerHasWords() {
        for why in ContinueHere.Obstacle.allCases { #expect(!why.title.isEmpty && !why.detail.isEmpty) }
        #expect(ContinueHere.Arrival.here.title("Notes") == "Notes is on this Mac now")
        #expect(ContinueHere.Arrival.stayed.title("Notes") == "Notes stays on the phone")
    }
}
