import Foundation

// Pure value types describing one scrcpy 5.0.1 session. No I/O: `ScrcpyCommandBuilder` turns a
// config into an argument array (never a shell string), and `ScrcpySessionManager` runs it.

public enum ScrcpyVideoCodec: String, Sendable, CaseIterable {
    case h264
    case h265
}

/// SDL render driver hint. Metal is the default on macOS.
public enum ScrcpyRenderDriver: String, Sendable, CaseIterable {
    case metal
    case opengl
    case software
}

/// `--capture-orientation` lock for screen mirroring.
public enum ScrcpyRotationLock: Equatable, Sendable {
    /// Follows the phone's display rotation (scrcpy default).
    case unlocked
    /// Locked to whatever the display orientation is at launch (`@`).
    case initial
    /// Locked relative to the natural orientation (`@0`, `@90`, `@180`, `@270`).
    case locked(degrees: Int)
}

public enum ScrcpyQualityPreset: String, Sendable, CaseIterable {
    case balanced
    case sharp
    case lowLatency
    /// Applied automatically on the Wi-Fi bridge when the user is on untouched Balanced. The
    /// quality chips list their presets explicitly and do not offer this one.
    case wifi
}

public struct ScrcpyScreenOptions: Equatable, Sendable {
    /// Longest side in pixels (`--max-size`); `nil` keeps the native resolution.
    public var maxSize: Int?
    public var maxFPS: Int?
    /// Video bit rate in bits per second.
    public var bitRate: Int?
    public var codec: ScrcpyVideoCodec
    public var renderDriver: ScrcpyRenderDriver
    public var rotationLock: ScrcpyRotationLock
    public var flexDisplay: Bool
    public var audioEnabled: Bool
    public var stayAwake: Bool
    public var screenOff: Bool
    public var alwaysOnTop: Bool
    public var borderless: Bool
    /// Absolute `.mp4` / `.mkv` path for `--record`.
    public var recordPath: String?

    public init(
        maxSize: Int? = nil,
        maxFPS: Int? = nil,
        bitRate: Int? = nil,
        codec: ScrcpyVideoCodec = .h264,
        renderDriver: ScrcpyRenderDriver = .metal,
        rotationLock: ScrcpyRotationLock = .unlocked,
        flexDisplay: Bool = false,
        audioEnabled: Bool = true,
        stayAwake: Bool = false,
        screenOff: Bool = false,
        alwaysOnTop: Bool = false,
        borderless: Bool = false,
        recordPath: String? = nil
    ) {
        self.maxSize = maxSize
        self.maxFPS = maxFPS
        self.bitRate = bitRate
        self.codec = codec
        self.renderDriver = renderDriver
        self.rotationLock = rotationLock
        self.flexDisplay = flexDisplay
        self.audioEnabled = audioEnabled
        self.stayAwake = stayAwake
        self.screenOff = screenOff
        self.alwaysOnTop = alwaysOnTop
        self.borderless = borderless
        self.recordPath = recordPath
    }

    public static func preset(_ preset: ScrcpyQualityPreset) -> ScrcpyScreenOptions {
        ScrcpyScreenOptions().applying(preset)
    }

    /// Replaces only the quality knobs (size, fps, bit rate, codec). The render driver, rotation
    /// lock and every window / power option are kept, so switching presets never drops a pinned
    /// Metal renderer or rotation.
    public func applying(_ preset: ScrcpyQualityPreset) -> ScrcpyScreenOptions {
        var o = self
        switch preset {
        case .balanced:
            o.maxSize = 1920
            o.maxFPS = 60
            o.bitRate = 8_000_000
            o.codec = .h264
        case .sharp:
            o.maxSize = nil
            o.maxFPS = 60
            o.bitRate = 16_000_000
            o.codec = .h265
        case .lowLatency:
            o.maxSize = 1280
            o.maxFPS = 60
            o.bitRate = 4_000_000
            o.codec = .h264
        case .wifi:
            // A heavier picture costs the sound its gain: 16 Mbit/s at full size lost four times as much.
            o.maxSize = 1600
            o.maxFPS = 60
            o.bitRate = 6_000_000
            o.codec = .h264
        }
        return o
    }

    /// The preset on the Mirror page whose values these are; nil once one of them was changed by hand.
    public var matchingPreset: ScrcpyQualityPreset? {
        [ScrcpyQualityPreset.balanced, .sharp, .lowLatency].first { applying($0) == self }
    }

    /// The quality knobs are exactly Balanced's, i.e. the user has not chosen anything else.
    public var isUntouchedBalanced: Bool {
        applying(.balanced) == self
    }
}

/// `--window-x/-y/-width/-height`: content rect in points, origin at the top-left of the primary screen.
public struct ScrcpyWindowFrame: Equatable, Sendable {
    public var x: Int
    public var y: Int
    public var width: Int
    public var height: Int

    public init(x: Int, y: Int, width: Int, height: Int) {
        self.x = x
        self.y = y
        self.width = width
        self.height = height
    }
}

/// `--mouse`: `sdk` keeps the Mac pointer free (so it can reach Conduit's taskbar); `uhid`
/// captures it inside the window.
public enum ScrcpyMouseMode: String, Sendable, CaseIterable {
    case sdk
    case uhid
}

/// `--display-ime-policy` for scrcpy's virtual display.
public enum ScrcpyDisplayImePolicy: String, Sendable, CaseIterable {
    case local
    case fallback
    case hide
}

/// 1-Click PC Mode: a separate virtual display sized like a desktop monitor. Optional fields add
/// their flag only when set.
public struct ScrcpyDesktopOptions: Equatable, Sendable {
    public var width: Int
    public var height: Int
    public var dpi: Int
    public var renderDriver: ScrcpyRenderDriver
    public var audioEnabled: Bool
    public var startApp: String?
    public var codec: ScrcpyVideoCodec?
    /// Video bit rate in bits per second.
    public var bitRate: Int?
    public var maxFPS: Int?
    public var windowFrame: ScrcpyWindowFrame?
    public var borderless: Bool
    public var keyboard: ScrcpyKeyboardMode?
    public var mouse: ScrcpyMouseMode?
    /// `--mouse-bind`, e.g. `++++:bhsn` forwards every click and keeps the shortcuts on Shift.
    public var mouseBind: String?
    public var imePolicy: ScrcpyDisplayImePolicy?
    /// `--no-vd-destroy-content`: apps move to the phone screen when PC Mode closes.
    public var moveAppsToPhoneOnClose: Bool
    /// `false` adds `--no-vd-system-decorations`: no system bars and no OEM home on the display.
    public var systemDecorations: Bool

    public init(width: Int = 1920, height: Int = 1080, dpi: Int = 160,
                renderDriver: ScrcpyRenderDriver = .metal, audioEnabled: Bool = true,
                startApp: String? = nil, codec: ScrcpyVideoCodec? = nil, bitRate: Int? = nil, maxFPS: Int? = nil,
                windowFrame: ScrcpyWindowFrame? = nil, borderless: Bool = false,
                keyboard: ScrcpyKeyboardMode? = nil, mouse: ScrcpyMouseMode? = nil, mouseBind: String? = nil,
                imePolicy: ScrcpyDisplayImePolicy? = nil, moveAppsToPhoneOnClose: Bool = false,
                systemDecorations: Bool = true) {
        self.width = width
        self.height = height
        self.dpi = dpi
        self.renderDriver = renderDriver
        self.audioEnabled = audioEnabled
        self.startApp = startApp
        self.codec = codec
        self.bitRate = bitRate
        self.maxFPS = maxFPS
        self.windowFrame = windowFrame
        self.borderless = borderless
        self.keyboard = keyboard
        self.mouse = mouse
        self.mouseBind = mouseBind
        self.imePolicy = imePolicy
        self.moveAppsToPhoneOnClose = moveAppsToPhoneOnClose
        self.systemDecorations = systemDecorations
    }

    /// Bit rate cap on the encrypted Wi-Fi bridge.
    public static let bridgeBitRate = ScrcpyRouteTuning.bridgeMaxBitRate
}

public enum ScrcpyCameraFacing: String, Sendable, CaseIterable {
    case back
    case front

    public var toggled: ScrcpyCameraFacing { self == .back ? .front : .back }
}

public enum ScrcpyCameraAspectRatio: Equatable, Sendable {
    case sensor
    case ratio(width: Int, height: Int)

    public static let fourByThree = ScrcpyCameraAspectRatio.ratio(width: 4, height: 3)
    public static let sixteenByNine = ScrcpyCameraAspectRatio.ratio(width: 16, height: 9)
}

/// `--record-format` for a camera recording. MKV stays playable if the recording is cut off.
public enum ScrcpyRecordFormat: String, Sendable, CaseIterable {
    case mp4
    case mkv

    /// The format a `.mp4` / `.mkv` path implies (case-insensitive), nil for anything else.
    public init?(pathExtension: String) {
        self.init(rawValue: pathExtension.lowercased())
    }
}

public struct ScrcpyCameraOptions: Equatable, Sendable {
    public var facing: ScrcpyCameraFacing
    public var aspectRatio: ScrcpyCameraAspectRatio?
    /// Longest side cap (`--max-size`); keeps high-MP phone cameras within hardware encoder limits.
    public var maxSize: Int?
    /// Bits per second; nil: scrcpy's default, or the Wi-Fi cap.
    public var bitRate: Int?
    /// Initial zoom (1.0 = no zoom); `nil` leaves the camera default.
    public var zoom: Double?
    /// Back lens only; ignored for the front camera.
    public var torch: Bool
    /// `--capture-orientation` value: "0", "90", "180" or "270".
    public var captureOrientation: String
    public var renderDriver: ScrcpyRenderDriver
    /// Plays the phone microphone on the Mac. Off by default.
    public var audioEnabled: Bool
    /// Absolute `.mp4` / `.mkv` path for `--record`; nil previews without recording.
    public var recordPath: String?
    /// `--record-format`; nil lets scrcpy pick from the extension. Must match the extension.
    public var recordFormat: ScrcpyRecordFormat?
    /// Records the phone microphone with the video (`--audio-source=mic`). Only read while
    /// recording; a recording without it is video only.
    public var recordAudio: Bool

    public init(facing: ScrcpyCameraFacing = .back, aspectRatio: ScrcpyCameraAspectRatio? = nil, maxSize: Int? = nil, bitRate: Int? = nil,
                zoom: Double? = nil, torch: Bool = false, captureOrientation: String = "0",
                renderDriver: ScrcpyRenderDriver = .metal, audioEnabled: Bool = false,
                recordPath: String? = nil, recordFormat: ScrcpyRecordFormat? = nil, recordAudio: Bool = false) {
        self.facing = facing
        self.aspectRatio = aspectRatio
        self.maxSize = maxSize
        self.bitRate = bitRate
        self.zoom = zoom
        self.torch = torch
        self.captureOrientation = captureOrientation
        self.renderDriver = renderDriver
        self.audioEnabled = audioEnabled
        self.recordPath = recordPath
        self.recordFormat = recordFormat
        self.recordAudio = recordAudio
    }

    public var isRecording: Bool { recordPath != nil }

    /// The microphone is captured: for the recording while one runs, else for playback.
    public var capturesAudio: Bool { isRecording ? recordAudio : audioEnabled }

    /// The captured microphone is also played on the Mac.
    public var playsAudio: Bool { capturesAudio && audioEnabled }

    /// The same camera settings without any recording fields.
    public var previewOnly: ScrcpyCameraOptions {
        var o = self
        o.recordPath = nil
        o.recordFormat = nil
        o.recordAudio = false
        return o
    }
}

/// One phone app in its own virtual display window.
public struct ScrcpyAppWindowOptions: Equatable, Sendable {
    public var package: String
    public var width: Int?
    public var height: Int?
    public var dpi: Int?
    public var renderDriver: ScrcpyRenderDriver
    public var keyboard: ScrcpyKeyboardMode?
    public var mouse: ScrcpyMouseMode?
    /// `--mouse-bind`, e.g. `++++:bhsn` forwards every click and keeps the shortcuts on Shift.
    public var mouseBind: String?
    public var imePolicy: ScrcpyDisplayImePolicy?
    /// Plays the phone's whole sound, not this app's alone: Android forwards all of it or nothing.
    public var audioEnabled = true
    /// The window opens empty for an app that runs already, and hands it back to the phone when it ends, however it ends
    /// (`ContinueHere`).
    public var takesRunningApp = false

    public init(package: String, width: Int? = nil, height: Int? = nil, dpi: Int? = nil,
                renderDriver: ScrcpyRenderDriver = .metal, keyboard: ScrcpyKeyboardMode? = nil,
                mouse: ScrcpyMouseMode? = nil, mouseBind: String? = nil, imePolicy: ScrcpyDisplayImePolicy? = nil) {
        self.package = package
        self.width = width
        self.height = height
        self.dpi = dpi
        self.renderDriver = renderDriver
        self.keyboard = keyboard
        self.mouse = mouse
        self.mouseBind = mouseBind
        self.imePolicy = imePolicy
    }

    /// The App Window Conduit opens from the Apps tab: a phone-sized display (vivo's launcher
    /// stays stable at that size, CP2-1) with the G5 input defaults: a real HID keyboard whose soft
    /// keyboard shows in the window (`--display-ime-policy=local`), and an SDK mouse that forwards
    /// every button (right-click is BUTTON_SECONDARY; Shift+click keeps Back / Home).
    public static func conduitDefault(package: String) -> ScrcpyAppWindowOptions {
        ScrcpyAppWindowOptions(package: package, keyboard: .uhid, mouse: .sdk, mouseBind: "++++:bhsn", imePolicy: .local)
    }

    /// The window for "Continue here". Always as large and as dense as the phone's screen, and without a made-up keyboard:
    /// any other size, and a keyboard the phone's screen does not have, make Android build the app's page anew.
    public static func continued(package: String) -> ScrcpyAppWindowOptions {
        var options = conduitDefault(package: package)
        options.takesRunningApp = true
        options.keyboard = .sdk
        return options
    }

    /// The same App Window on a display of its own size; scrcpy takes the density from the phone's.
    public static func landscape(package: String, width: Int, height: Int) -> ScrcpyAppWindowOptions {
        var options = conduitDefault(package: package)
        options.width = width
        options.height = height
        return options
    }
}

/// Window titles of Conduit's own scrcpy windows. PC Mode and App Windows share the
/// `Conduit · ` prefix, so a window manager rule such as AeroSpace's `^Conduit · ` floats them.
public enum ConduitWindowTitle {
    public static let prefix = "Conduit · "
    public static let pcMode = prefix + "PC Mode"
    /// Longest app name kept, in characters; longer names end with `…`.
    public static let maxNameCharacters = 64
    /// Unicode scalars kept in the name, so the whole title stays within scrcpy's 128-scalar cap
    /// even for emoji sequences.
    static let maxNameScalars = 100

    /// `Conduit · <name>`: control characters, bidi controls and invisible separators removed,
    /// whitespace runs and line breaks collapsed to one space, trimmed and capped.
    /// An empty result falls back to `fallback` (the package name), then to `App`.
    public static func appWindow(name: String, fallback: String) -> String {
        prefix + (cleanName(name) ?? cleanName(fallback) ?? "App")
    }

    /// Bidi embeddings, overrides and isolates, directional marks, and invisible separators
    /// (zero-width space, word joiner, BOM). Joiners (ZWJ, ZWNJ) are kept: emoji and scripts use them.
    static func isDropped(_ s: Unicode.Scalar) -> Bool {
        switch s.value {
        case 0x061C, 0x200B, 0x200E, 0x200F, 0x202A...0x202E, 0x2060, 0x2066...0x2069, 0xFEFF: return true
        default: break
        }
        switch s.properties.generalCategory {
        case .control, .unassigned, .surrogate, .privateUse: return true
        default: return false
        }
    }

    static func cleanName(_ raw: String) -> String? {
        var scalars = String.UnicodeScalarView()
        var pendingSpace = false
        for s in raw.unicodeScalars {
            // Tabs, line breaks (\n, U+2028) and every space become one space between words.
            if s.properties.isWhitespace {
                pendingSpace = !scalars.isEmpty
                continue
            }
            if isDropped(s) { continue }
            if pendingSpace {
                scalars.append(" ")
                pendingSpace = false
            }
            scalars.append(s)
        }
        let cleaned = String(scalars)
        guard !cleaned.isEmpty else { return nil }
        var out = ""
        var count = 0
        var scalarCount = 0
        for ch in cleaned {
            let n = ch.unicodeScalars.count
            guard count < maxNameCharacters, scalarCount + n <= maxNameScalars else {
                return out.trimmingCharacters(in: .whitespaces) + "…"
            }
            out.append(ch)
            count += 1
            scalarCount += n
        }
        return out
    }
}

public enum ScrcpyMode: Equatable, Sendable {
    case screen(ScrcpyScreenOptions)
    case desktop(ScrcpyDesktopOptions)
    case camera(ScrcpyCameraOptions)
    case appWindow(ScrcpyAppWindowOptions)
    /// The phone's sound alone, uncompressed, without a window.
    case sound
}

/// `--keyboard`: `uhid` simulates a real HID keyboard (full key repeat, shortcuts, IME-free
/// typing); `sdk` injects Android key events.
public enum ScrcpyKeyboardMode: String, Sendable, CaseIterable {
    case sdk
    case uhid
}

/// Extra flags for a session that runs over Wi-Fi through the encrypted ADB bridge: a small
/// jitter buffer and a real HID keyboard. `nil` fields leave scrcpy's defaults.
public struct ScrcpyWifiTuning: Equatable, Sendable {
    public var keyboard: ScrcpyKeyboardMode?
    /// `--video-buffer` in ms: smooths Wi-Fi jitter at the cost of that much latency.
    public var videoBufferMs: Int?
    /// `--audio-buffer` in ms (scrcpy's default is 50).
    public var audioBufferMs: Int?
    /// `--video-bit-rate` for the modes that set none of their own (Camera, App Windows). Mirror
    /// and PC Mode carry their (capped) bit rate in their options instead.
    public var maxBitRate: Int?

    public init(keyboard: ScrcpyKeyboardMode? = nil, videoBufferMs: Int? = nil, audioBufferMs: Int? = nil,
                maxBitRate: Int? = nil) {
        self.keyboard = keyboard
        self.videoBufferMs = videoBufferMs
        self.audioBufferMs = audioBufferMs
        self.maxBitRate = maxBitRate
    }

    /// Defaults for the encrypted Wi-Fi bridge.
    public static let bridge = ScrcpyWifiTuning(keyboard: .uhid, videoBufferMs: ScrcpyRouteTuning.bridgeMinVideoBufferMs,
                                                audioBufferMs: ScrcpyRouteTuning.bridgeAudioBufferMs, maxBitRate: ScrcpyRouteTuning.bridgeMaxBitRate)
}

/// How a session's picture is tuned for the route it runs on (HANDOFF A3 / 10.3).
///
/// - USB: nothing changes; the flags stay byte-identical.
/// - Encrypted Wi-Fi bridge, every stream (Mirror, PC Mode, Camera, App Windows): at most
///   8 Mbit/s (Mirror: 16) and at least a 50 ms video buffer, plus the HID keyboard.
/// - Mirror: untouched Balanced takes the gentler Wi-Fi preset; a picture the user chose keeps its size.
/// - The same bridge over network cables on both ends: the buffers stay, Balanced and PC Mode run as on
///   USB. At most 16 Mbit/s there too: while the phone switches apps, 24 costs the sound three times the
///   gaps 6 to 16 do (V2437, 100 Mbit adapter, 2026-12-26), and those come from the phone.
public enum ScrcpyRouteTuning {
    public enum Route: Equatable, Sendable {
        case usb
        case bridge
        case cable
    }

    /// Bit rate cap on the encrypted Wi-Fi bridge.
    public static let bridgeMaxBitRate = 8_000_000
    /// The Mirror's own cap, for a picture the user chose (Sharp).
    public static let mirrorBridgeMaxBitRate = 16_000_000
    /// Smallest `--video-buffer` on the bridge.
    public static let bridgeMinVideoBufferMs = 50
    /// `--audio-buffer` on the bridge. While the phone starts or switches apps its sound arrives late in
    /// bursts, and 80 ms ran dry. 200 ms leaves a little less silence, but trails the picture more.
    public static let bridgeAudioBufferMs = 150

    /// - Parameter wired: this Mac and the phone both reach the router over a cable.
    public static func route(forSerial serial: String?, isBridgeSerial: (String) -> Bool, wired: Bool = false) -> Route {
        guard let serial, isBridgeSerial(serial) else { return .usb }
        return wired ? .cable : .bridge
    }

    /// The bit rate a Mirror with these options really gets, in bit/s.
    public static func mirrorBitRate(_ options: ScrcpyScreenOptions, route: Route) -> Int? {
        guard case .screen(let o) = apply(ScrcpyConfig(mode: .screen(options)), route: route).mode else { return nil }
        return o.bitRate
    }

    /// Said below the slider when the Mirror gets less than it shows.
    public static func bitRateNote(_ options: ScrcpyScreenOptions, route: Route) -> String? {
        guard let chosen = options.bitRate, let real = mirrorBitRate(options, route: route), real < chosen else { return nil }
        let mbps = "\(real / 1_000_000) Mbps"
        return options.isUntouchedBalanced
            ? "Runs at \(mbps) over Wi-Fi, with a smaller picture. Pick another value to use exactly that"
            : "Runs at \(mbps) without USB: more makes the phone's sound stutter"
    }

    public static func apply(_ config: ScrcpyConfig, route: Route) -> ScrcpyConfig {
        guard route != .usb else { return config }
        var c = config
        var tuning = c.wifiTuning ?? .bridge
        tuning.videoBufferMs = max(tuning.videoBufferMs ?? 0, bridgeMinVideoBufferMs)
        tuning.maxBitRate = min(tuning.maxBitRate ?? bridgeMaxBitRate, bridgeMaxBitRate)
        c.wifiTuning = tuning
        switch c.mode {
        case .screen(var o):
            if route == .bridge, o.isUntouchedBalanced { o = o.applying(.wifi) }
            o.bitRate = min(o.bitRate ?? mirrorBridgeMaxBitRate, mirrorBridgeMaxBitRate)
            c.mode = .screen(o)
        case .desktop(var o):
            // Bit rate only: the virtual display's size and density are PC Mode's layout.
            o.bitRate = route == .cable ? min(o.bitRate ?? mirrorBridgeMaxBitRate, mirrorBridgeMaxBitRate) : capped(o.bitRate)
            c.mode = .desktop(o)
        case .camera(var o) where o.bitRate != nil:
            o.bitRate = capped(o.bitRate)
            c.mode = .camera(o)
        case .camera, .appWindow:
            // Capped through `tuning.maxBitRate`; their resolution is left alone.
            break
        case .sound:
            break
        }
        return c
    }

    /// `nil` (scrcpy's default) becomes the cap explicitly, so the cap never depends on scrcpy's default.
    static func capped(_ bitRate: Int?) -> Int {
        min(bitRate ?? bridgeMaxBitRate, bridgeMaxBitRate)
    }
}

public struct ScrcpyConfig: Equatable, Sendable {
    public var mode: ScrcpyMode
    /// adb serial; `nil` lets scrcpy pick the only connected device.
    public var serial: String?
    public var windowTitle: String?
    /// Set for Wi-Fi bridge sessions; `nil` on USB keeps today's exact flags.
    public var wifiTuning: ScrcpyWifiTuning?
    /// Android's own H.264 encoder, for a phone whose video chip does not work; `nil`: the phone's choice.
    public var videoEncoder: String?
    /// For a phone without an Opus encoder: the sound goes uncompressed, or as AAC into a recording.
    public var avoidsOpus = false
    /// Game Mode and controllers (`ScrcpyInput.wanted`).
    public var input = ScrcpyInput()
    /// Where the Mirror's or the camera's window opens; `nil`: scrcpy's choice.
    public var place: ScrcpyWindowPlace?
    /// How far the Mirror's view is turned, clockwise.
    public var quarterTurns = 0
    /// scrcpy counts the pictures it shows and says so every second.
    public var reportsFrames = false

    /// What an encoder on the processor is asked for at most. Measured on a Galaxy J6 (2026-12-25) while
    /// the picture moves: 1280 px at 30 gives 16-20 fps, 1024 px at 60 gives 28-30. A desktop or an app
    /// window has small text, so there the size counts more.
    public var softwareLimits: (size: Int, fps: Int) {
        switch mode {
        case .screen, .camera, .sound: return (1024, 60)
        case .desktop, .appWindow: return (1280, 30)
        }
    }

    public init(mode: ScrcpyMode, serial: String? = nil, windowTitle: String? = nil,
                wifiTuning: ScrcpyWifiTuning? = nil) {
        self.mode = mode
        self.serial = serial
        self.windowTitle = windowTitle
        self.wifiTuning = wifiTuning
    }

    /// The `--record` file of a screen or camera session, nil when it does not record.
    public var recordPath: String? {
        switch mode {
        case .screen(let o): return o.recordPath
        case .camera(let o): return o.recordPath
        case .desktop, .appWindow, .sound: return nil
        }
    }

    /// Plays the phone's own sound on the Mac, which silences the phone meanwhile. The microphone
    /// of a camera session is something else.
    public var forwardsPhoneSound: Bool {
        switch mode {
        case .screen(let o): return o.audioEnabled
        case .desktop(let o): return o.audioEnabled
        case .appWindow(let o): return o.audioEnabled
        case .sound: return true
        case .camera: return false
        }
    }

    /// The picture is the display as it is, so a place in one is the same place in the other. Conduit's mouse
    /// helper on the phone depends on it. A locked picture stays as it is when the display turns.
    public var picturesTheWholeDisplay: Bool {
        switch mode {
        case .screen(let o): return o.rotationLock == .unlocked
        case .desktop, .appWindow: return true
        case .camera, .sound: return false
        }
    }

    /// For a window beside the sound's own stream: two are heard twice.
    /// A recording keeps its sound.
    public func withoutPhoneSound() -> ScrcpyConfig {
        guard recordPath == nil else { return self }
        var c = self
        switch c.mode {
        case .screen(var o):
            o.audioEnabled = false
            c.mode = .screen(o)
        case .desktop(var o):
            o.audioEnabled = false
            c.mode = .desktop(o)
        case .appWindow(var o):
            o.audioEnabled = false
            c.mode = .appWindow(o)
        case .camera, .sound:
            break
        }
        return c
    }

    /// Bridge tuning (`ScrcpyRouteTuning`, HANDOFF A3): the jitter buffer, the HID keyboard and the
    /// bit rate caps. Resolutions and PC Mode geometry are never changed.
    public func tunedForBridge() -> ScrcpyConfig {
        ScrcpyRouteTuning.apply(self, route: .bridge)
    }
}

public enum ScrcpyConfigError: Error, Equatable, Sendable {
    case invalidPackage
    case invalidSerial
    case invalidOrientation
    case invalidValue(String)
}
