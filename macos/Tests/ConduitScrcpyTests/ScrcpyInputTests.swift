import CoreGraphics
import Foundation
import Testing
@testable import ConduitScrcpy

/// Game Mode, controllers, the kept window place and the frame counter, as scrcpy arguments.
struct ScrcpyInputTests {
    private func args(_ config: ScrcpyConfig) throws -> [String] { try ScrcpyCommandBuilder.arguments(for: config) }

    private func config(_ mode: ScrcpyMode, game: Bool = false, gamepads: Bool = false) -> ScrcpyConfig {
        var c = ScrcpyConfig(mode: mode)
        c.input = ScrcpyInput(gameMode: game, gamepads: gamepads)
        return c
    }

    private func values(_ option: String, _ args: [String]) -> [String] {
        args.filter { $0.hasPrefix(option + "=") }.map { String($0.dropFirst(option.count + 1)) }
    }

    private let modes: [ScrcpyMode] = [.screen(ScrcpyScreenOptions()), .desktop(ScrcpyDesktopOptions()),
                                       .appWindow(.conduitDefault(package: "com.a.b"))]

    // MARK: Game Mode

    @Test func olderPhonesAreToldWhatIsMissing() throws {
        func why(_ mode: ScrcpyMode, _ sdk: Int?) throws -> String? {
            ScrcpyNeeds.problem(mode, arguments: try ScrcpyCommandBuilder.arguments(for: ScrcpyConfig(mode: mode, serial: "S1")), sdk: sdk)
        }
        let app = ScrcpyMode.appWindow(ScrcpyAppWindowOptions(package: "com.example.app"))
        #expect(try why(.screen(ScrcpyScreenOptions()), 28) == nil)
        #expect(try why(.desktop(ScrcpyDesktopOptions()), 28)?.contains("PC Mode needs Android 10") == true)
        #expect(try why(app, 28)?.contains("App windows need Android 10") == true)
        #expect(try why(app, 29) == nil && why(app, nil) == nil)
        #expect(try why(.camera(ScrcpyCameraOptions()), 30)?.contains("Android 12") == true)
        #expect(try why(.camera(ScrcpyCameraOptions()), 31) == nil)
        #expect(try why(.sound, 29)?.contains("Android 11") == true && why(.sound, 30) == nil)
    }

    @Test func nothingChangesUnlessAskedFor() throws {
        for mode in modes + [.camera(ScrcpyCameraOptions()), .sound] {
            let a = try args(ScrcpyConfig(mode: mode))
            for option in ["--gamepad", "--shortcut-mod", "--window-x", "--display-orientation", "--fullscreen", "--print-fps",
                           "--no-terminal-title"] where !a.isEmpty {
                #expect(!a.contains { $0 == option || $0.hasPrefix(option + "=") }, "\(option)")
            }
        }
        #expect(try values("--mouse", args(ScrcpyConfig(mode: .screen(ScrcpyScreenOptions())))).isEmpty)
    }

    @Test func gameModeMakesMouseAndKeyboardRealDevices() throws {
        let a = try args(config(.screen(.preset(.balanced)), game: true))
        #expect(values("--mouse", a) == ["uhid"])
        #expect(values("--keyboard", a) == ["uhid"])
        // One key alone frees the pointer: left ⌥ belongs to Conduit's own ⌃⌥ shortcuts.
        #expect(values("--shortcut-mod", a) == ["lsuper"])
        // The picture is the one that was chosen.
        #expect(values("--max-size", a) == ["1920"] && values("--video-bit-rate", a) == ["8000000"])
    }

    /// The Wi-Fi tuning brings a keyboard of its own.
    @Test func eachOptionOnceOverWiFi() throws {
        for mode in modes {
            let a = try args(config(mode, game: true, gamepads: true).tunedForBridge())
            for option in ["--mouse", "--keyboard", "--shortcut-mod", "--gamepad"] {
                #expect(values(option, a).count == 1, "\(option)")
            }
            #expect(values("--keyboard", a) == ["uhid"])
        }
    }

    /// With a locked picture a click would land elsewhere once the phone turns.
    @Test func theMouseHelperNeedsTheDisplayAsItIs() {
        func whole(_ mode: ScrcpyMode) -> Bool { ScrcpyConfig(mode: mode, windowTitle: "").picturesTheWholeDisplay }
        #expect(whole(.screen(ScrcpyScreenOptions())))
        #expect(!whole(.screen(ScrcpyScreenOptions(rotationLock: .initial))))
        #expect(!whole(.screen(ScrcpyScreenOptions(rotationLock: .locked(degrees: 90)))))
        #expect(whole(.screen(ScrcpyScreenOptions(flexDisplay: true))))
        #expect(!whole(.screen(ScrcpyScreenOptions(rotationLock: .locked(degrees: 90), flexDisplay: true))))
        #expect(!whole(.sound))
    }

    /// Right-click as Back is for the pointer; a game gets every button.
    @Test func theRightClickBindingGivesWay() throws {
        let desktop = ScrcpyDesktopOptions(keyboard: .uhid, mouse: .sdk, mouseBind: "bhsn:++++", imePolicy: .local)
        let a = try args(config(.desktop(desktop), game: true))
        // Also with Shift, which would be Back and Home without a word about it.
        #expect(values("--mouse-bind", a) == ["++++:++++"])
        #expect(values("--mouse", a) == ["uhid"])
        #expect(values("--display-ime-policy", a) == ["local"])
        // Without Game Mode it stays.
        #expect(try values("--mouse-bind", args(config(.desktop(desktop), gamepads: true))) == ["bhsn:++++"])
    }

    @Test func goesWithScreenOffAudioAndTheOtherSwitches() throws {
        let all = ScrcpyScreenOptions(audioEnabled: false, stayAwake: true, screenOff: true, alwaysOnTop: true, borderless: true)
        let a = try args(config(.screen(all), game: true, gamepads: true))
        for option in ["--no-audio", "--stay-awake", "--turn-screen-off", "--always-on-top", "--window-borderless",
                       "--mouse=uhid", "--keyboard=uhid", "--gamepad=uhid"] {
            #expect(a.filter { $0 == option }.count == 1, "\(option)")
        }
        // The sound's own stream takes it out of the window; the rest stays.
        let loud = config(.screen(ScrcpyScreenOptions()), game: true).withoutPhoneSound()
        #expect(loud.input.gameMode)
        #expect(try args(loud).contains("--no-audio"))
    }

    @Test func goesWithAndroidsOwnEncoder() throws {
        var c = config(.screen(.preset(.sharp)), game: true, gamepads: true)
        c.videoEncoder = "c2.android.avc.encoder"
        let a = try args(c)
        #expect(values("--mouse", a) == ["uhid"] && values("--gamepad", a) == ["uhid"])
        #expect(values("--video-encoder", a) == ["c2.android.avc.encoder"])
    }

    @Test func cameraAndSoundHaveNoInput() throws {
        for mode in [ScrcpyMode.camera(ScrcpyCameraOptions()), .sound] {
            let plain = try args(ScrcpyConfig(mode: mode))
            #expect(try args(config(mode, game: true, gamepads: true)) == plain)
        }
    }

    // MARK: Controllers

    @Test func controllersWithoutGameModeChangeNothingElse() throws {
        for mode in modes {
            let plain = try args(ScrcpyConfig(mode: mode))
            #expect(try args(config(mode, gamepads: true)) == plain + ["--gamepad=uhid"])
        }
    }

    // MARK: What a window gets

    @Test func whatAWindowGets() {
        let screen = ScrcpyMode.screen(ScrcpyScreenOptions())
        let flex = ScrcpyMode.screen(ScrcpyScreenOptions(flexDisplay: true))
        let app = ScrcpyMode.appWindow(.conduitDefault(package: "com.a.b"))
        let pc = ScrcpyMode.desktop(ScrcpyDesktopOptions())
        func input(_ mode: ScrcpyMode, sdk: Int?, refused: Bool = false) -> ScrcpyInput {
            ScrcpyInput.wanted(for: mode, gameMode: true, gamepads: true, phoneSdk: sdk, phoneRefuses: refused)
        }
        let both = ScrcpyInput(gameMode: true, gamepads: true), pads = ScrcpyInput(gamepads: true), none = ScrcpyInput()
        // The phone's own screen: any version.
        #expect(input(screen, sdk: 30) == both && input(screen, sdk: 36) == both && input(screen, sdk: nil) == both)
        // Below Android 15 they would act on the phone's own screen instead of the display shown.
        #expect(input(flex, sdk: 34) == none && input(flex, sdk: 35) == both && input(flex, sdk: nil) == both)
        // Game Mode is the Mirror's; controllers work in every window.
        #expect(input(app, sdk: 34) == none && input(app, sdk: 35) == pads)
        #expect(input(pc, sdk: 34) == none && input(pc, sdk: 36) == pads)
        #expect(input(.sound, sdk: 36) == none && input(.camera(ScrcpyCameraOptions()), sdk: 36) == none)
        // The phone did not allow them: the window is worth more.
        #expect(input(screen, sdk: 28, refused: true) == none)
        // Neither asked for.
        #expect(ScrcpyInput.wanted(for: screen, gameMode: false, gamepads: false, phoneSdk: 36, phoneRefuses: false) == none)
    }

    // MARK: Switching while it runs

    @Test func switchingAMirrorThatRuns() {
        func change(_ o: ScrcpyScreenOptions, sdk: Int? = 36) -> GameModeChange {
            GameModeChange.whileRunning(.screen(o), turningOn: true, phoneSdk: sdk)
        }
        #expect(change(ScrcpyScreenOptions()) == .restart)
        // A restart ends the display and the apps on it.
        #expect(change(ScrcpyScreenOptions(flexDisplay: true)) == .nextStart)
        #expect(change(ScrcpyScreenOptions(flexDisplay: true), sdk: 34) == .refused(.needsAndroid15))
        // It would cut the file.
        #expect(change(ScrcpyScreenOptions(recordPath: "/tmp/a.mp4")) == .refused(.recording))
        #expect(change(ScrcpyScreenOptions(flexDisplay: true, recordPath: "/tmp/a.mp4")) == .refused(.recording))
        for other in [ScrcpyMode.appWindow(.conduitDefault(package: "com.a.b")), .sound] {
            #expect(GameModeChange.whileRunning(other, turningOn: true, phoneSdk: 36, canSwitch: true) == .refused(.mirrorOnly))
        }
        // Off has to work wherever on did.
        #expect(GameModeChange.whileRunning(.screen(ScrcpyScreenOptions(flexDisplay: true)), turningOn: false, phoneSdk: 34) == .nextStart)
    }

    @Test func aClientThatCanSwitchKeepsItsWindow() {
        func change(_ mode: ScrcpyMode, on: Bool = true, sdk: Int? = 36, canSwitch: Bool = true) -> GameModeChange {
            GameModeChange.whileRunning(mode, turningOn: on, phoneSdk: sdk, canSwitch: canSwitch)
        }
        let pc = ScrcpyMode.desktop(ScrcpyDesktopOptions()), flex = ScrcpyMode.screen(ScrcpyScreenOptions(flexDisplay: true))
        #expect(change(pc) == .live && change(pc, on: false) == .live && change(pc, sdk: nil) == .live)
        // PC Mode never starts again for it: that would close its apps.
        #expect(change(pc, canSwitch: false) == .refused(.needsOwnClient))
        #expect(change(pc, sdk: 34) == .refused(.needsAndroid15), "the mouse would move on the phone's own screen")
        #expect(change(flex) == .live)
        #expect(change(flex, sdk: 34) == .refused(.needsAndroid15))
        // The phone's own screen: any version, and a recording goes on.
        #expect(change(.screen(ScrcpyScreenOptions()), sdk: 30) == .live)
        #expect(change(.screen(ScrcpyScreenOptions(recordPath: "/tmp/a.mp4"))) == .live)
    }

    // MARK: Place and size

    private let laptop = CGRect(x: 0, y: 0, width: 1470, height: 956)
    private let right = CGRect(x: 1470, y: -100, width: 1920, height: 1080)

    @Test func theWindowKeepsItsPlace() {
        // Its bounds have the title bar; scrcpy's numbers are the picture's.
        let w = CGRect(x: 100.4, y: 60, width: 405.6, height: 930)
        #expect(ScrcpyWindowPlace(bounds: w, screens: [laptop], titleBar: 28) == .at(x: 100, y: 88, width: 406))
        #expect(ScrcpyWindowPlace(bounds: w, screens: [laptop], titleBar: 0) == .at(x: 100, y: 60, width: 406))
        // A tiny window still opens again.
        #expect(ScrcpyWindowPlace(bounds: CGRect(x: 5, y: 60, width: 90, height: 200), screens: [laptop], titleBar: 28) == .at(x: 5, y: 88, width: 160))
        let second = CGRect(x: 1600, y: -40, width: 500, height: 900)
        #expect(ScrcpyWindowPlace(bounds: second, screens: [laptop, right], titleBar: 28) == .at(x: 1600, y: -12, width: 500))
    }

    @Test func fullScreenStaysFullScreen() {
        #expect(ScrcpyWindowPlace(bounds: laptop, screens: [laptop, right], titleBar: 28) == .fullScreen)
        // Below the camera notch.
        #expect(ScrcpyWindowPlace(bounds: CGRect(x: 0, y: 32, width: 1470, height: 924), screens: [laptop], titleBar: 28) == .fullScreen)
        #expect(ScrcpyWindowPlace(bounds: right, screens: [laptop, right], titleBar: 28) == .fullScreen)
        // As high as the screen is not as wide.
        #expect(ScrcpyWindowPlace(bounds: CGRect(x: 0, y: 32, width: 430, height: 924), screens: [laptop], titleBar: 28) == .at(x: 0, y: 60, width: 430))
        #expect(ScrcpyWindowPlace(bounds: .zero, screens: [laptop], titleBar: 28) == nil)
    }

    @Test func placeAsArguments() throws {
        var c = ScrcpyConfig(mode: .screen(ScrcpyScreenOptions()))
        c.place = .at(x: -20, y: 88, width: 406)
        // The height follows from the picture, so an estimate never adds up over many switches.
        #expect(try Array(args(c).suffix(3)) == ["--window-x=-20", "--window-y=88", "--window-width=406"])
        c.place = .fullScreen
        #expect(try args(c).last == "--fullscreen")
        // scrcpy refuses a window size together with a flexible display.
        c.mode = .screen(ScrcpyScreenOptions(flexDisplay: true))
        c.place = .at(x: 5, y: 6, width: 700)
        #expect(try Array(args(c).suffix(2)) == ["--window-x=5", "--window-y=6"])
        c.place = .at(x: 5, y: 6, width: 1)
        #expect(throws: ScrcpyConfigError.invalidValue("windowFrame")) { try args(c) }
        // The camera's window comes back where it was when the lens is switched.
        c = ScrcpyConfig(mode: .camera(ScrcpyCameraOptions()))
        c.place = .at(x: 40, y: 50, width: 640)
        #expect(try Array(args(c).suffix(3)) == ["--window-x=40", "--window-y=50", "--window-width=640"])
        // PC Mode has its own frame.
        var pc = ScrcpyConfig(mode: .desktop(ScrcpyDesktopOptions()))
        pc.place = .fullScreen
        #expect(try args(pc) == args(ScrcpyConfig(mode: .desktop(ScrcpyDesktopOptions()))))
    }

    @Test func theTurnedViewStaysTurned() throws {
        var c = ScrcpyConfig(mode: .screen(ScrcpyScreenOptions()))
        for (turns, value) in [(0, nil), (1, "90"), (2, "180"), (3, "270"), (4, nil), (5, "90"), (-1, "270")] as [(Int, String?)] {
            c.quarterTurns = turns
            #expect(try values("--display-orientation", args(c)).first == value, "\(turns)")
        }
    }

    // MARK: Frame counter

    @Test func countsFramesOnlyWithAPicture() throws {
        for mode in modes + [.camera(ScrcpyCameraOptions())] {
            var c = ScrcpyConfig(mode: mode)
            c.reportsFrames = true
            // Its output goes to a pseudo terminal then, which must not get title sequences.
            #expect(try Array(args(c).suffix(2)) == ["--print-fps", "--no-terminal-title"])
        }
        var sound = ScrcpyConfig(mode: .sound)
        sound.reportsFrames = true
        #expect(try args(sound) == args(ScrcpyConfig(mode: .sound)))
    }
}
