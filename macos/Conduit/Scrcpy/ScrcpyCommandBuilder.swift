import Foundation

/// Turns a `ScrcpyConfig` into scrcpy 5.0.1 arguments. The result is an argument array for
/// `Process` (no shell is ever involved); every value is validated or generated from typed fields,
/// and package names must match the Android package grammar before they reach `--start-app`.
public enum ScrcpyCommandBuilder {
    public static let captureOrientations: Set<String> = ["0", "90", "180", "270"]

    public static func arguments(for config: ScrcpyConfig) throws -> [String] {
        var args: [String] = []
        if let serial = config.serial {
            guard isValidSerial(serial) else { throw ScrcpyConfigError.invalidSerial }
            args.append("--serial=\(serial)")
        }
        switch config.mode {
        case .screen(let o): try appendScreen(o, to: &args)
        case .desktop(let o): try appendDesktop(o, tuning: config.wifiTuning, to: &args)
        case .camera(let o): try appendCamera(o, to: &args)
        case .appWindow(let o): try appendAppWindow(o, to: &args)
        case .sound: appendSound(to: &args)
        }
        if let tuning = config.wifiTuning {
            try appendWifiTuning(tuning, mode: config.mode, to: &args)
        }
        try appendInput(config, to: &args)
        if let name = config.videoEncoder, config.mode != .sound { try useSoftwareEncoder(name, limits: config.softwareLimits, in: &args) }
        if config.avoidsOpus, !args.contains(where: { $0 == "--no-audio" || $0.hasPrefix("--audio-codec=") }) {
            args.append("--audio-codec=" + (config.recordPath == nil ? "raw" : "aac"))
        }
        if let title = config.windowTitle.map(sanitizedTitle), !title.isEmpty {
            args.append("--window-title=\(title)")
        }
        return args
    }

    /// Replaces the session's codec, and caps its picture size and rate: smaller wishes stay.
    private static func useSoftwareEncoder(_ name: String, limits: (size: Int, fps: Int),
                                           in args: inout [String]) throws {
        guard !name.isEmpty, name.utf8.count <= 64,
              name.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber || "._-".contains($0)) }) else {
            throw ScrcpyConfigError.invalidValue("videoEncoder")
        }
        func capped(_ option: String, _ limit: Int) -> String {
            let asked = args.first { $0.hasPrefix(option) }.flatMap { Int($0.dropFirst(option.count)) }
            return option + String(min(asked ?? limit, limit))
        }
        let own = [capped("--max-size=", limits.size), capped("--max-fps=", limits.fps),
                   "--video-codec=h264", "--video-encoder=\(name)"]
        args.removeAll { a in ["--max-size=", "--max-fps=", "--video-codec="].contains { a.hasPrefix($0) } }
        args += own
    }

    // MARK: Wi-Fi bridge tuning

    private static let bufferRange = 0...1000

    private static func appendWifiTuning(_ t: ScrcpyWifiTuning, mode: ScrcpyMode, to args: inout [String]) throws {
        // It has neither a picture nor a keyboard, and its own buffer.
        if mode == .sound { return }
        // The camera source has no input to control; PC Mode and App Windows may set their own keyboard.
        if let keyboard = t.keyboard, !isCamera(mode), ownKeyboard(mode) == nil {
            args.append("--keyboard=\(keyboard.rawValue)")
        }
        // PC Mode already sets its own (larger) video buffer in appendDesktop.
        if let ms = t.videoBufferMs, !isDesktop(mode) {
            guard bufferRange.contains(ms) else { throw ScrcpyConfigError.invalidValue("videoBuffer") }
            args.append("--video-buffer=\(ms)")
        }
        if let ms = t.audioBufferMs, audioEnabled(mode) {
            guard bufferRange.contains(ms) else { throw ScrcpyConfigError.invalidValue("audioBuffer") }
            args.append("--audio-buffer=\(ms)")
        }
        // Camera and App Windows carry no bit rate of their own; Mirror and PC Mode have theirs capped.
        if let b = t.maxBitRate, !setsOwnBitRate(mode) {
            guard (100_000...200_000_000).contains(b) else { throw ScrcpyConfigError.invalidValue("bitRate") }
            args.append("--video-bit-rate=\(b)")
        }
    }

    private static func setsOwnBitRate(_ mode: ScrcpyMode) -> Bool {
        switch mode {
        case .screen(let o): return o.bitRate != nil
        case .desktop(let o): return o.bitRate != nil
        case .camera(let o): return o.bitRate != nil
        case .appWindow, .sound: return false
        }
    }

    private static func isCamera(_ mode: ScrcpyMode) -> Bool {
        if case .camera = mode { return true }
        return false
    }

    private static func isDesktop(_ mode: ScrcpyMode) -> Bool {
        if case .desktop = mode { return true }
        return false
    }

    private static func ownKeyboard(_ mode: ScrcpyMode) -> ScrcpyKeyboardMode? {
        switch mode {
        case .desktop(let o): return o.keyboard
        case .appWindow(let o): return o.keyboard
        case .screen, .camera, .sound: return nil
        }
    }

    /// Only add an audio buffer when the session actually forwards audio.
    private static func audioEnabled(_ mode: ScrcpyMode) -> Bool {
        switch mode {
        case .screen(let o): return o.audioEnabled
        case .desktop(let o): return o.audioEnabled
        case .camera(let o): return o.playsAudio
        case .appWindow(let o): return o.audioEnabled
        case .sound: return true
        }
    }

    // MARK: Modes

    private static func appendScreen(_ o: ScrcpyScreenOptions, to args: inout [String]) throws {
        if o.flexDisplay {
            // scrcpy only resizes displays it created itself: mirror on a virtual display that
            // starts at the main display's size and follows the window.
            args += ["--new-display", "--flex-display"]
        }
        try appendQuality(maxSize: o.maxSize, maxFPS: o.maxFPS, bitRate: o.bitRate, codec: o.codec, to: &args)
        args.append("--render-driver=\(o.renderDriver.rawValue)")
        switch o.rotationLock {
        case .unlocked: break
        case .initial: args.append("--capture-orientation=@")
        case .locked(let deg):
            guard captureOrientations.contains(String(deg)) else { throw ScrcpyConfigError.invalidOrientation }
            args.append("--capture-orientation=@\(deg)")
        }
        if !o.audioEnabled { args.append("--no-audio") }
        if o.stayAwake { args.append("--stay-awake") }
        if o.screenOff { args.append("--turn-screen-off") }
        if o.alwaysOnTop { args.append("--always-on-top") }
        if o.borderless { args.append("--window-borderless") }
        let format = try appendRecording(path: o.recordPath, format: nil, to: &args)
        // As for the camera: AAC plays everywhere an MP4 does.
        if format == .mp4, o.audioEnabled { args.append("--audio-codec=aac") }
    }

    private static func appendDesktop(_ o: ScrcpyDesktopOptions, tuning: ScrcpyWifiTuning?, to args: inout [String]) throws {
        args.append("--new-display=\(try displaySpec(width: o.width, height: o.height, dpi: o.dpi))")
        if let pkg = o.startApp {
            guard isValidPackage(pkg) else { throw ScrcpyConfigError.invalidPackage }
            args.append("--start-app=\(pkg)")
        }
        // One --video-buffer only: the larger of PC Mode's 100 ms and any Wi-Fi tuning.
        let buffer = max(100, tuning?.videoBufferMs ?? 0)
        guard bufferRange.contains(buffer) else { throw ScrcpyConfigError.invalidValue("videoBuffer") }
        args += ["--keep-active", "--video-buffer=\(buffer)", "--render-driver=\(o.renderDriver.rawValue)"]
        if let f = o.maxFPS {
            guard (1...240).contains(f) else { throw ScrcpyConfigError.invalidValue("maxFPS") }
            args.append("--max-fps=\(f)")
        }
        if let b = o.bitRate {
            guard (100_000...200_000_000).contains(b) else { throw ScrcpyConfigError.invalidValue("bitRate") }
            args.append("--video-bit-rate=\(b)")
        }
        if let codec = o.codec { args.append("--video-codec=\(codec.rawValue)") }
        if let keyboard = o.keyboard { args.append("--keyboard=\(keyboard.rawValue)") }
        if let mouse = o.mouse { args.append("--mouse=\(mouse.rawValue)") }
        if let bind = o.mouseBind {
            guard isValidMouseBind(bind) else { throw ScrcpyConfigError.invalidValue("mouseBind") }
            args.append("--mouse-bind=\(bind)")
        }
        if let ime = o.imePolicy { args.append("--display-ime-policy=\(ime.rawValue)") }
        if o.moveAppsToPhoneOnClose { args.append("--no-vd-destroy-content") }
        if !o.systemDecorations { args.append("--no-vd-system-decorations") }
        if let frame = o.windowFrame { try appendWindowFrame(frame, to: &args) }
        if o.borderless { args.append("--window-borderless") }
        if !o.audioEnabled { args.append("--no-audio") }
    }

    static let windowOriginRange = -32_768...32_768
    static let windowSizeRange = 160...16_384

    private static func appendWindowFrame(_ f: ScrcpyWindowFrame, to args: inout [String]) throws {
        guard windowOriginRange.contains(f.x), windowOriginRange.contains(f.y),
              windowSizeRange.contains(f.width), windowSizeRange.contains(f.height) else {
            throw ScrcpyConfigError.invalidValue("windowFrame")
        }
        args += ["--window-x=\(f.x)", "--window-y=\(f.y)", "--window-width=\(f.width)", "--window-height=\(f.height)"]
    }

    /// One or two groups of exactly four of `+ - b h s n`, separated by `:`.
    static func isValidMouseBind(_ s: String) -> Bool {
        let groups = s.split(separator: ":", omittingEmptySubsequences: false)
        guard (1...2).contains(groups.count) else { return false }
        return groups.allSatisfy { g in g.count == 4 && g.allSatisfy { "+-bhsn".contains($0) } }
    }

    private static func appendCamera(_ o: ScrcpyCameraOptions, to args: inout [String]) throws {
        guard captureOrientations.contains(o.captureOrientation) else { throw ScrcpyConfigError.invalidOrientation }
        args += ["--video-source=camera", "--camera-facing=\(o.facing.rawValue)"]
        switch o.aspectRatio {
        case nil: break
        case .sensor?: args.append("--camera-ar=sensor")
        case .ratio(let w, let h)?:
            guard (1...100).contains(w), (1...100).contains(h) else { throw ScrcpyConfigError.invalidValue("aspectRatio") }
            args.append("--camera-ar=\(w):\(h)")
        }
        if let m = o.maxSize {
            guard (64...8192).contains(m) else { throw ScrcpyConfigError.invalidValue("maxSize") }
            args.append("--max-size=\(m)")
        }
        if let b = o.bitRate {
            guard (100_000...200_000_000).contains(b) else { throw ScrcpyConfigError.invalidValue("bitRate") }
            args.append("--video-bit-rate=\(b)")
        }
        if let zoom = o.zoom {
            guard zoom.isFinite, (0.1...100).contains(zoom) else { throw ScrcpyConfigError.invalidValue("zoom") }
            args.append("--camera-zoom=\(formatDecimal(zoom))")
        }
        if o.torch && o.facing == .back { args.append("--camera-torch") }
        args.append("--capture-orientation=\(o.captureOrientation)")
        args.append("--render-driver=\(o.renderDriver.rawValue)")
        let format = try appendRecording(path: o.recordPath, format: o.recordFormat, to: &args)
        if o.capturesAudio {
            // Explicit, although scrcpy picks the microphone for a camera source by itself.
            args.append("--audio-source=mic")
            // Recording without listening: no playback, so no echo through the Mac speakers.
            if !o.playsAudio { args.append("--no-audio-playback") }
            // scrcpy's default Opus is not supported by every MP4 player (QuickTime on older
            // macOS, Photos, iOS); AAC is. MKV keeps Opus.
            if o.isRecording && format == .mp4 { args.append("--audio-codec=aac") }
        } else {
            args.append("--no-audio")
        }
    }

    /// `--record` / `--record-format`. Returns the container in use (explicit or from the
    /// extension), nil when not recording.
    private static func appendRecording(path: String?, format: ScrcpyRecordFormat?,
                                        to args: inout [String]) throws -> ScrcpyRecordFormat? {
        guard let path else {
            // scrcpy refuses a record format without a recording.
            if format != nil { throw ScrcpyConfigError.invalidValue("recordFormat") }
            return nil
        }
        guard isValidRecordPath(path),
              let implied = ScrcpyRecordFormat(pathExtension: (path as NSString).pathExtension) else {
            throw ScrcpyConfigError.invalidValue("recordPath")
        }
        if let format, format != implied { throw ScrcpyConfigError.invalidValue("recordFormat") }
        args.append("--record=\(path)")
        if let format { args.append("--record-format=\(format.rawValue)") }
        return format ?? implied
    }

    private static func appendAppWindow(_ o: ScrcpyAppWindowOptions, to args: inout [String]) throws {
        guard isValidPackage(o.package) else { throw ScrcpyConfigError.invalidPackage }
        switch (o.width, o.height) {
        case let (w?, h?):
            args.append("--new-display=\(try displaySpec(width: w, height: h, dpi: o.dpi))")
        case (nil, nil):
            if let dpi = o.dpi {
                guard (72...640).contains(dpi) else { throw ScrcpyConfigError.invalidValue("dpi") }
                args.append("--new-display=/\(dpi)")
            } else {
                args.append("--new-display")
            }
        default:
            throw ScrcpyConfigError.invalidValue("width and height must be set together")
        }
        args.append(o.takesRunningApp ? "--no-vd-destroy-content" : "--start-app=\(o.package)")
        args.append("--render-driver=\(o.renderDriver.rawValue)")
        if let keyboard = o.keyboard { args.append("--keyboard=\(keyboard.rawValue)") }
        if let mouse = o.mouse { args.append("--mouse=\(mouse.rawValue)") }
        if let bind = o.mouseBind {
            guard isValidMouseBind(bind) else { throw ScrcpyConfigError.invalidValue("mouseBind") }
            args.append("--mouse-bind=\(bind)")
        }
        if let ime = o.imePolicy { args.append("--display-ime-policy=\(ime.rawValue)") }
        if !o.audioEnabled { args.append("--no-audio") }
    }

    /// The phone's mix goes over the link uncompressed: 48 kHz, 16 bit, stereo. scrcpy then plays it up to
    /// 2 % faster or slower to keep the buffer level, as the two clocks differ.
    private static let soundBufferMs = 200

    private static func appendSound(to args: inout [String]) {
        args += ["--no-video", "--no-window", "--no-control", "--require-audio", "--audio-codec=raw",
                 "--audio-buffer=\(soundBufferMs)"]
    }

    // MARK: Helpers

    private static func appendQuality(maxSize: Int?, maxFPS: Int?, bitRate: Int?, codec: ScrcpyVideoCodec,
                                      to args: inout [String]) throws {
        if let m = maxSize {
            guard (64...8192).contains(m) else { throw ScrcpyConfigError.invalidValue("maxSize") }
            args.append("--max-size=\(m)")
        }
        if let f = maxFPS {
            guard (1...240).contains(f) else { throw ScrcpyConfigError.invalidValue("maxFPS") }
            args.append("--max-fps=\(f)")
        }
        if let b = bitRate {
            guard (100_000...200_000_000).contains(b) else { throw ScrcpyConfigError.invalidValue("bitRate") }
            args.append("--video-bit-rate=\(b)")
        }
        args.append("--video-codec=\(codec.rawValue)")
    }

    private static func displaySpec(width: Int, height: Int, dpi: Int?) throws -> String {
        guard (320...7680).contains(width), (320...7680).contains(height) else {
            throw ScrcpyConfigError.invalidValue("display size")
        }
        guard let dpi else { return "\(width)x\(height)" }
        guard (72...640).contains(dpi) else { throw ScrcpyConfigError.invalidValue("dpi") }
        return "\(width)x\(height)/\(dpi)"
    }

    /// "1.5", "2", "0.25": locale-independent, no exponent, trailing zeros dropped.
    static func formatDecimal(_ v: Double) -> String {
        var s = String(format: "%.3f", v)
        while s.hasSuffix("0") { s.removeLast() }
        if s.hasSuffix(".") { s.removeLast() }
        return s
    }

    /// Android package grammar: >= 2 dot-separated segments of `[A-Za-z][A-Za-z0-9_]*`, <= 255 bytes.
    public static func isValidPackage(_ name: String) -> Bool {
        guard !name.isEmpty, name.utf8.count <= 255 else { return false }
        let segments = name.split(separator: ".", omittingEmptySubsequences: false)
        guard segments.count >= 2 else { return false }
        return segments.allSatisfy { seg in
            guard let first = seg.unicodeScalars.first, isASCIILetter(first) else { return false }
            return seg.unicodeScalars.allSatisfy { isASCIILetter($0) || ("0"..."9").contains($0) || $0 == "_" }
        }
    }

    /// adb serials: USB serials and `host:port` for TCP/IP devices.
    public static func isValidSerial(_ s: String) -> Bool {
        guard !s.isEmpty, s.utf8.count <= 64 else { return false }
        return s.unicodeScalars.allSatisfy {
            isASCIILetter($0) || ("0"..."9").contains($0) || $0 == "." || $0 == "_" || $0 == ":" || $0 == "-"
        }
    }

    private static func isASCIILetter(_ c: Unicode.Scalar) -> Bool {
        ("a"..."z").contains(c) || ("A"..."Z").contains(c)
    }

    /// An absolute local `.mp4` / `.mkv` file path: non-empty, at most 1024 bytes, no control
    /// characters (NUL included), no `.` / `..` / empty components, not a folder, and a file name
    /// before the extension.
    public static func isValidRecordPath(_ path: String) -> Bool {
        guard path.hasPrefix("/"), !path.hasSuffix("/"), path.utf8.count <= 1024 else { return false }
        guard !path.unicodeScalars.contains(where: { $0.properties.generalCategory == .control }) else { return false }
        let components = path.split(separator: "/", omittingEmptySubsequences: false).dropFirst()
        guard !components.contains(where: { $0.isEmpty || $0 == "." || $0 == ".." }) else { return false }
        let name = path as NSString
        guard !(name.lastPathComponent as NSString).deletingPathExtension.isEmpty else { return false }
        return ScrcpyRecordFormat(pathExtension: name.pathExtension) != nil
    }

    private static func sanitizedTitle(_ t: String) -> String {
        let cleaned = String(String.UnicodeScalarView(t.unicodeScalars.filter { $0.properties.generalCategory != .control }))
        return String(cleaned.prefix(128))
    }
}
