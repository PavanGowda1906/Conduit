import CoreGraphics
import Foundation

// Game Mode, controllers, and what a window keeps when it is started again. Pure; the arguments are
// checked against scrcpy 5.0.1 (`app/src/cli.c`, `mouse_capture.c`).

/// Devices of this Mac that a window passes on to the phone as if they were plugged into it (UHID).
public struct ScrcpyInput: Equatable, Sendable {
    /// Mouse and keyboard: the pointer is locked in the window and hidden, games turn the camera with it
    /// and hide their touch buttons.
    public var gameMode: Bool
    /// Controllers, also ones connected later. Without one nothing is created on the phone.
    public var gamepads: Bool

    public init(gameMode: Bool = false, gamepads: Bool = false) {
        self.gameMode = gameMode
        self.gamepads = gamepads
    }

    /// Android ties such devices to a separate display from this version on (Android 15). Before, they act
    /// on the phone's own screen, whatever the window shows.
    public static let separateDisplaySdk = 35

    /// - `phoneSdk`: nil when it is not known yet.
    /// - `phoneRefuses`: it did not allow such devices before, which ends scrcpy.
    public static func wanted(for mode: ScrcpyMode, gameMode: Bool, gamepads: Bool, phoneSdk: Int?,
                              phoneRefuses: Bool) -> ScrcpyInput {
        guard mode.takesInput, !phoneRefuses else { return ScrcpyInput() }
        if mode.hasOwnDisplay, let phoneSdk, phoneSdk < separateDisplaySdk { return ScrcpyInput() }
        return ScrcpyInput(gameMode: gameMode && mode.isMirror, gamepads: gamepads)
    }
}

/// What a click on Game Mode does to a window that is open. scrcpy itself decides about its mouse when it
/// starts; Conduit's own client can change it later.
public enum GameModeChange: Equatable, Sendable {
    /// The window stays as it is.
    case live
    /// Closed and opened again at the same place.
    case restart
    /// It has a display of its own, which would end with the apps on it.
    case nextStart
    case refused(Reason)

    public enum Reason: Equatable, Sendable {
        case recording
        case needsAndroid15
        case needsOwnClient
        case mirrorOnly

        public var message: String {
            switch self {
            case .recording: return "Stop the recording first."
            case .needsAndroid15: return "With Flex Display and in PC Mode it needs Android 15 or newer."
            case .needsOwnClient: return "In PC Mode it needs the scrcpy that is bundled with Conduit."
            case .mirrorOnly: return "Game Mode works in the Mirror and in PC Mode."
            }
        }
    }

    /// `canSwitch`: the window's client can change its mouse while it runs.
    public static func whileRunning(_ mode: ScrcpyMode, turningOn: Bool, phoneSdk: Int?, canSwitch: Bool = false) -> GameModeChange {
        let fits = !mode.hasOwnDisplay || !turningOn || phoneSdk.map { $0 >= ScrcpyInput.separateDisplaySdk } ?? true
        switch mode {
        case .screen(let o):
            if canSwitch, fits { return .live }
            // The new window would cut the file.
            if o.recordPath != nil { return .refused(.recording) }
            guard mode.hasOwnDisplay else { return .restart }
            return fits ? .nextStart : .refused(.needsAndroid15)
        case .desktop:
            guard fits else { return .refused(.needsAndroid15) }
            return canSwitch ? .live : .refused(.needsOwnClient)
        case .appWindow, .camera, .sound:
            return .refused(.mirrorOnly)
        }
    }
}

/// Where a window was, for the one that takes its place.
public enum ScrcpyWindowPlace: Equatable, Sendable {
    /// The picture's top-left corner and width, in points from the top-left of the first screen. Its height
    /// follows from the phone's screen.
    case at(x: Int, y: Int, width: Int)
    case fullScreen

    /// The menu bar's strip beside the camera, which a full screen window leaves out.
    private static let notch: CGFloat = 50

    /// `bounds`: the window with its title bar, `screens`: all of them, in the same coordinates.
    public init?(bounds: CGRect, screens: [CGRect], titleBar: CGFloat) {
        guard bounds.width >= 1, bounds.height >= 1 else { return nil }
        // Only full screen gives a phone's picture the whole width: its shape is kept otherwise.
        if screens.contains(where: {
            abs($0.minX - bounds.minX) < 1 && abs($0.width - bounds.width) < 1
                && abs($0.maxY - bounds.maxY) < 1 && $0.height - bounds.height < Self.notch
        }) {
            self = .fullScreen
            return
        }
        let sizes = ScrcpyCommandBuilder.windowSizeRange
        self = .at(x: Int(bounds.minX.rounded()), y: Int((bounds.minY + titleBar).rounded()),
                   width: min(max(Int(bounds.width.rounded()), sizes.lowerBound), sizes.upperBound))
    }
}

extension ScrcpyMode {
    var isMirror: Bool {
        if case .screen = self { return true }
        return false
    }

    /// Shows a display made for it, not the phone's own screen.
    var hasOwnDisplay: Bool {
        switch self {
        case .screen(let o): return o.flexDisplay
        case .desktop, .appWindow: return true
        case .camera, .sound: return false
        }
    }

    var takesInput: Bool {
        switch self {
        case .screen, .desktop, .appWindow: return true
        case .camera, .sound: return false
        }
    }
}

extension ScrcpyCommandBuilder {
    /// The key that frees the pointer in Game Mode, and scrcpy's only shortcut key then. Its default has left
    /// ⌥ as well, which Conduit's ⌃⌥ shortcuts press.
    static let gameModeReleaseKey = "lsuper"

    /// Last, as it replaces what the mode and the Wi-Fi tuning chose: scrcpy takes each option once.
    static func appendInput(_ config: ScrcpyConfig, to args: inout [String]) throws {
        if config.mode.takesInput {
            if config.input.gameMode {
                // Every button is the game's, also with Shift, which is Back and Home otherwise.
                args.removeAll { a in ["--keyboard=", "--mouse=", "--mouse-bind="].contains { a.hasPrefix($0) } }
                args += ["--mouse=\(ScrcpyMouseMode.uhid.rawValue)", "--mouse-bind=++++:++++", "--keyboard=\(ScrcpyKeyboardMode.uhid.rawValue)",
                         "--shortcut-mod=\(gameModeReleaseKey)"]
            }
            if config.input.gamepads { args.append("--gamepad=uhid") }
        }
        if case .screen(let o) = config.mode {
            let turns = ((config.quarterTurns % 4) + 4) % 4
            if turns != 0 { args.append("--display-orientation=\(turns * 90)") }
            if let place = config.place { try appendPlace(place, resizesDisplay: o.flexDisplay, to: &args) }
        } else if case .camera = config.mode, let place = config.place {
            try appendPlace(place, resizesDisplay: false, to: &args)
        }
        if config.reportsFrames, config.mode != .sound { args += ["--print-fps", "--no-terminal-title"] }
    }

    private static func appendPlace(_ place: ScrcpyWindowPlace, resizesDisplay: Bool, to args: inout [String]) throws {
        switch place {
        case .fullScreen:
            args.append("--fullscreen")
        case .at(let x, let y, let width):
            guard windowOriginRange.contains(x), windowOriginRange.contains(y), windowSizeRange.contains(width) else {
                throw ScrcpyConfigError.invalidValue("windowFrame")
            }
            args += ["--window-x=\(x)", "--window-y=\(y)"]
            if !resizesDisplay { args.append("--window-width=\(width)") }
        }
    }
}
