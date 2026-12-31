import XCTest
@testable import ConduitScrcpy

final class ScrcpyCommandBuilderTests: XCTestCase {
    private func args(_ mode: ScrcpyMode, serial: String? = nil, title: String? = nil) throws -> [String] {
        try ScrcpyCommandBuilder.arguments(for: ScrcpyConfig(mode: mode, serial: serial, windowTitle: title))
    }

    // MARK: Sound alone

    func testSoundAlone() throws {
        let expected = ["--no-video", "--no-window", "--no-control", "--require-audio", "--audio-codec=raw", "--audio-buffer=200"]
        XCTAssertEqual(try args(.sound), expected)
        // Nothing of the picture's Wi-Fi tuning, and no keyboard, which needs the control channel.
        XCTAssertEqual(try bridged(.sound).filter { !$0.hasPrefix("--serial") && !$0.hasPrefix("--window-title") }, expected)
    }

    func testWhatForwardsThePhonesSound() {
        func forwards(_ mode: ScrcpyMode) -> Bool { ScrcpyConfig(mode: mode).forwardsPhoneSound }
        XCTAssertTrue(forwards(.sound))
        XCTAssertTrue(forwards(.screen(ScrcpyScreenOptions())))
        XCTAssertTrue(forwards(.desktop(ScrcpyDesktopOptions())))
        XCTAssertTrue(forwards(.appWindow(.conduitDefault(package: "com.a.b"))))
        // The microphone, which leaves the phone's own sound alone.
        XCTAssertFalse(forwards(.camera(ScrcpyCameraOptions(audioEnabled: true))))
    }

    /// Two windows that both play it are heard twice.
    func testAWindowWithoutThePhonesSound() throws {
        for mode in [ScrcpyMode.screen(ScrcpyScreenOptions()), .desktop(ScrcpyDesktopOptions()),
                     .appWindow(.conduitDefault(package: "com.a.b"))] {
            let config = ScrcpyConfig(mode: mode)
            XCTAssertFalse(try ScrcpyCommandBuilder.arguments(for: config).contains("--no-audio"))
            let quiet = config.withoutPhoneSound()
            XCTAssertFalse(quiet.forwardsPhoneSound)
            let a = try ScrcpyCommandBuilder.arguments(for: quiet.tunedForBridge())
            XCTAssertTrue(a.contains("--no-audio"))
            XCTAssertFalse(a.contains { $0.hasPrefix("--audio-buffer") })
        }
        // A recording keeps its sound.
        let take = ScrcpyConfig(mode: .screen(ScrcpyScreenOptions(recordPath: take)))
        XCTAssertEqual(take.withoutPhoneSound(), take)
    }

    func testAnAppWindowOverWiFiHasTheWiFiAudioBuffer() throws {
        XCTAssertTrue(try bridged(.appWindow(.conduitDefault(package: "com.a.b"))).contains("--audio-buffer=150"))
    }

    // MARK: Screen

    func testBalancedPresetScreenMirror() throws {
        XCTAssertEqual(try args(.screen(.preset(.balanced))), [
            "--max-size=1920", "--max-fps=60", "--video-bit-rate=8000000", "--video-codec=h264",
            "--render-driver=metal",
        ])
    }

    func testPresetsDiffer() throws {
        let sharp = try args(.screen(.preset(.sharp)))
        XCTAssertFalse(sharp.contains { $0.hasPrefix("--max-size") }, "sharp keeps native resolution")
        XCTAssertTrue(sharp.contains("--video-codec=h265"))
        XCTAssertTrue(sharp.contains("--video-bit-rate=16000000"))
        let low = try args(.screen(.preset(.lowLatency)))
        XCTAssertTrue(low.contains("--max-size=1280"))
        XCTAssertTrue(low.contains("--video-bit-rate=4000000"))
    }

    func testSwitchingPresetsKeepsRendererRotationAndWindowOptions() {
        var o = ScrcpyScreenOptions.preset(.balanced)
        o.renderDriver = .metal
        o.rotationLock = .locked(degrees: 90)
        o.alwaysOnTop = true
        o.audioEnabled = false
        for p in ScrcpyQualityPreset.allCases {
            let switched = o.applying(p)
            XCTAssertEqual(switched.renderDriver, .metal)
            XCTAssertEqual(switched.rotationLock, .locked(degrees: 90))
            XCTAssertTrue(switched.alwaysOnTop)
            XCTAssertFalse(switched.audioEnabled)
        }
        XCTAssertEqual(o.applying(.sharp).applying(.balanced), o)
    }

    func testDefaultRendererIsMetal() {
        XCTAssertEqual(ScrcpyScreenOptions().renderDriver, .metal)
        XCTAssertEqual(ScrcpyDesktopOptions().renderDriver, .metal)
        XCTAssertEqual(ScrcpyCameraOptions().renderDriver, .metal)
        XCTAssertEqual(ScrcpyAppWindowOptions(package: "com.a.b").renderDriver, .metal)
    }

    func testGranularScreenOptions() throws {
        let o = ScrcpyScreenOptions(
            maxSize: 1024, maxFPS: 30, bitRate: 2_000_000, codec: .h265, renderDriver: .opengl,
            rotationLock: .locked(degrees: 270), flexDisplay: true, audioEnabled: false, stayAwake: true,
            screenOff: true, alwaysOnTop: true, borderless: true, recordPath: "/Users/me/Movies/phone.mp4"
        )
        XCTAssertEqual(try args(.screen(o), serial: "R58N123ABC", title: "Conduit — Phone"), [
            "--serial=R58N123ABC",
            "--new-display", "--flex-display",
            "--max-size=1024", "--max-fps=30", "--video-bit-rate=2000000", "--video-codec=h265",
            "--render-driver=opengl", "--capture-orientation=@270",
            "--no-audio", "--stay-awake", "--turn-screen-off", "--always-on-top", "--window-borderless",
            "--record=/Users/me/Movies/phone.mp4",
            "--window-title=Conduit — Phone",
        ])
        var initial = ScrcpyScreenOptions()
        initial.rotationLock = .initial
        XCTAssertTrue(try args(.screen(initial)).contains("--capture-orientation=@"))
    }

    func testScreenValidation() {
        var o = ScrcpyScreenOptions()
        o.rotationLock = .locked(degrees: 45)
        XCTAssertThrowsError(try args(.screen(o))) { XCTAssertEqual($0 as? ScrcpyConfigError, .invalidOrientation) }
        o = ScrcpyScreenOptions(maxFPS: 0)
        XCTAssertThrowsError(try args(.screen(o)))
        o = ScrcpyScreenOptions(bitRate: 1)
        XCTAssertThrowsError(try args(.screen(o)))
        for bad in ["relative.mp4", "/tmp/x.txt", "/tmp/a\nb.mp4"] {
            XCTAssertThrowsError(try args(.screen(ScrcpyScreenOptions(recordPath: bad))), bad)
        }
        XCTAssertThrowsError(try args(.screen(ScrcpyScreenOptions()), serial: "a b")) {
            XCTAssertEqual($0 as? ScrcpyConfigError, .invalidSerial)
        }
        XCTAssertNoThrow(try args(.screen(ScrcpyScreenOptions()), serial: "192.168.1.5:5555"))
    }

    // MARK: PC Mode

    func testDesktopPCMode() throws {
        XCTAssertEqual(try args(.desktop(ScrcpyDesktopOptions(width: 2560, height: 1440, dpi: 200))), [
            "--new-display=2560x1440/200", "--keep-active", "--video-buffer=100", "--render-driver=metal",
        ])
        XCTAssertEqual(
            try args(.desktop(ScrcpyDesktopOptions(width: 1920, height: 1080, dpi: 160, startApp: "com.conduit.companion"))),
            ["--new-display=1920x1080/160", "--start-app=com.conduit.companion", "--keep-active", "--video-buffer=100", "--render-driver=metal"]
        )
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(startApp: "bad package"))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(width: 10, height: 1080, dpi: 160))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(dpi: 5000))))
    }

    func testDesktopPcModeInputWindowAndTeardownFlags() throws {
        let o = ScrcpyDesktopOptions(
            width: 2928, height: 1744, dpi: 320, startApp: "com.conduit.companion", codec: .h265,
            bitRate: 16_000_000, maxFPS: 60, windowFrame: ScrcpyWindowFrame(x: 3, y: 36, width: 1464, height: 872),
            borderless: true, keyboard: .uhid, mouse: .sdk, mouseBind: "++++:bhsn", imePolicy: .local,
            moveAppsToPhoneOnClose: true
        )
        XCTAssertEqual(try args(.desktop(o), title: "Conduit · PC Mode"), [
            "--new-display=2928x1744/320", "--start-app=com.conduit.companion",
            "--keep-active", "--video-buffer=100", "--render-driver=metal",
            "--max-fps=60", "--video-bit-rate=16000000", "--video-codec=h265",
            "--keyboard=uhid", "--mouse=sdk", "--mouse-bind=++++:bhsn", "--display-ime-policy=local",
            "--no-vd-destroy-content",
            "--window-x=3", "--window-y=36", "--window-width=1464", "--window-height=872", "--window-borderless",
            "--window-title=Conduit · PC Mode",
        ])
        var bare = ScrcpyDesktopOptions()
        bare.systemDecorations = false
        XCTAssertTrue(try args(.desktop(bare)).contains("--no-vd-system-decorations"))
        XCTAssertFalse(try args(.desktop(ScrcpyDesktopOptions())).contains("--no-vd-system-decorations"))
        // Negative origins (a screen left of the primary one) are fine.
        var left = ScrcpyDesktopOptions()
        left.windowFrame = ScrcpyWindowFrame(x: -1920, y: 116, width: 1920, height: 992)
        XCTAssertTrue(try args(.desktop(left)).contains("--window-x=-1920"))
    }

    func testDesktopRejectsBadMouseBindsAndFrames() {
        for bad in ["", "+++", "+++++", "bhsn:", "++++:++++:++++", "bhsx", "++++;reboot"] {
            XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(mouseBind: bad))), bad)
        }
        XCTAssertNoThrow(try args(.desktop(ScrcpyDesktopOptions(mouseBind: "bhsn"))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(windowFrame: ScrcpyWindowFrame(x: 0, y: 0, width: 10, height: 600)))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(windowFrame: ScrcpyWindowFrame(x: 99_999, y: 0, width: 800, height: 600)))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(bitRate: 5))))
        XCTAssertThrowsError(try args(.desktop(ScrcpyDesktopOptions(maxFPS: 0))))
    }

    // MARK: Camera

    func testCameraBackWithAllOptions() throws {
        let o = ScrcpyCameraOptions(facing: .back, aspectRatio: .fourByThree, zoom: 1.5, torch: true, captureOrientation: "90")
        XCTAssertEqual(try args(.camera(o)), [
            "--video-source=camera", "--camera-facing=back", "--camera-ar=4:3", "--camera-zoom=1.5",
            "--camera-torch", "--capture-orientation=90", "--render-driver=metal", "--no-audio",
        ])
    }

    func testCameraFrontNeverSendsTorchAndSupportsSensorRatio() throws {
        let o = ScrcpyCameraOptions(facing: .front, aspectRatio: .sensor, zoom: 2, torch: true, captureOrientation: "270")
        let a = try args(.camera(o))
        XCTAssertFalse(a.contains("--camera-torch"))
        XCTAssertTrue(a.contains("--camera-ar=sensor"))
        XCTAssertTrue(a.contains("--camera-zoom=2"))
        XCTAssertTrue(a.contains("--camera-facing=front"))
        XCTAssertTrue(a.contains("--capture-orientation=270"))
        XCTAssertEqual(ScrcpyCameraFacing.front.toggled, .back)
    }

    func testCameraMaxSize() throws {
        let o = ScrcpyCameraOptions(facing: .front, maxSize: 1920, captureOrientation: "270")
        let a = try args(.camera(o))
        XCTAssertTrue(a.contains("--max-size=1920"))
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(maxSize: 16))))
    }

    func testCameraValidation() {
        for bad in ["45", "@90", "flip0", "", "90; reboot"] {
            XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(captureOrientation: bad))), bad) {
                XCTAssertEqual($0 as? ScrcpyConfigError, .invalidOrientation)
            }
        }
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(zoom: .nan))))
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(zoom: 0))))
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(aspectRatio: .ratio(width: 0, height: 3)))))
        for o in ["0", "90", "180", "270"] {
            XCTAssertNoThrow(try args(.camera(ScrcpyCameraOptions(captureOrientation: o))))
        }
    }

    func testDecimalFormattingIsLocaleIndependent() {
        XCTAssertEqual(ScrcpyCommandBuilder.formatDecimal(1.5), "1.5")
        XCTAssertEqual(ScrcpyCommandBuilder.formatDecimal(2), "2")
        XCTAssertEqual(ScrcpyCommandBuilder.formatDecimal(0.25), "0.25")
        XCTAssertEqual(ScrcpyCommandBuilder.formatDecimal(10.0), "10")
    }

    // MARK: Camera recording

    private let take = "/Users/me/Movies/Conduit/Conduit-Camera-2025-12-04-061530.mp4"

    /// Phone Mic into MP4: the mic is recorded, not played on the Mac, and encoded as AAC.
    func testCameraRecordingWithMicToMP4() throws {
        let o = ScrcpyCameraOptions(facing: .back, maxSize: 1920, captureOrientation: "90",
                                    recordPath: take, recordFormat: .mp4, recordAudio: true)
        XCTAssertEqual(try args(.camera(o), serial: "TESTSERIAL00001", title: "Conduit — Phone Camera"), [
            "--serial=TESTSERIAL00001",
            "--video-source=camera", "--camera-facing=back", "--max-size=1920",
            "--capture-orientation=90", "--render-driver=metal",
            "--record=\(take)", "--record-format=mp4",
            "--audio-source=mic", "--no-audio-playback", "--audio-codec=aac",
            "--window-title=Conduit — Phone Camera",
        ])
    }

    func testCameraRecordingWithMicToMKVKeepsOpus() throws {
        let path = "/Users/me/Movies/Conduit/take.mkv"
        let a = try args(.camera(ScrcpyCameraOptions(recordPath: path, recordFormat: .mkv, recordAudio: true)))
        XCTAssertEqual(Array(a.suffix(4)), [
            "--record=\(path)", "--record-format=mkv", "--audio-source=mic", "--no-audio-playback",
        ])
        XCTAssertFalse(a.contains { $0.hasPrefix("--audio-codec") })
    }

    func testCameraRecordingVideoOnly() throws {
        let a = try args(.camera(ScrcpyCameraOptions(recordPath: take, recordFormat: .mp4, recordAudio: false)))
        XCTAssertEqual(Array(a.suffix(3)), ["--record=\(take)", "--record-format=mp4", "--no-audio"])
        XCTAssertFalse(a.contains("--audio-source=mic"))
    }

    /// The recording's audio choice wins over preview playback; playback stays on with the mic.
    func testCameraRecordingAudioAndPlayback() throws {
        let both = try args(.camera(ScrcpyCameraOptions(audioEnabled: true, recordPath: take, recordAudio: true)))
        XCTAssertTrue(both.contains("--audio-source=mic"))
        XCTAssertFalse(both.contains("--no-audio-playback"))
        let muted = try args(.camera(ScrcpyCameraOptions(audioEnabled: true, recordPath: take, recordAudio: false)))
        XCTAssertTrue(muted.contains("--no-audio"))
        XCTAssertFalse(muted.contains("--audio-source=mic"))
    }

    /// Without a recording, `recordAudio` is ignored: today's preview flags are unchanged.
    func testCameraPreviewIgnoresRecordAudio() throws {
        let a = try args(.camera(ScrcpyCameraOptions(recordAudio: true)))
        XCTAssertEqual(a.last, "--no-audio")
        XCTAssertFalse(a.contains { $0.hasPrefix("--record") || $0.hasPrefix("--audio") })
        let listen = try args(.camera(ScrcpyCameraOptions(audioEnabled: true)))
        XCTAssertEqual(listen.last, "--audio-source=mic")
    }

    /// No `--record-format` lets scrcpy use the extension; AAC still follows the MP4 container.
    func testCameraRecordFormatFromExtension() throws {
        let mp4 = try args(.camera(ScrcpyCameraOptions(recordPath: take, recordAudio: true)))
        XCTAssertFalse(mp4.contains { $0.hasPrefix("--record-format") })
        XCTAssertTrue(mp4.contains("--audio-codec=aac"))
        let mkv = try args(.camera(ScrcpyCameraOptions(recordPath: "/tmp/Take.MKV", recordAudio: true)))
        XCTAssertFalse(mkv.contains("--audio-codec=aac"))
        XCTAssertEqual(ScrcpyRecordFormat(pathExtension: "MP4"), .mp4)
        XCTAssertNil(ScrcpyRecordFormat(pathExtension: "mov"))
    }

    func testCameraRecordFormatMustMatchTheRecording() {
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(recordPath: take, recordFormat: .mkv)))) {
            XCTAssertEqual($0 as? ScrcpyConfigError, .invalidValue("recordFormat"))
        }
        // scrcpy refuses a record format without a recording.
        XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(recordFormat: .mp4)))) {
            XCTAssertEqual($0 as? ScrcpyConfigError, .invalidValue("recordFormat"))
        }
    }

    func testInvalidRecordPathsAreRejected() {
        let bad = [
            "", "relative.mp4", "~/Movies/x.mp4", "/tmp/x.txt", "/tmp/x", "/tmp/x.mov", "/tmp/.mp4",
            "/tmp/a\nb.mp4", "/tmp/a\u{0}b.mp4", "/tmp/a\u{1B}[31m.mp4", "/tmp/a\tb.mkv",
            "/tmp/../etc/x.mp4", "/tmp/./x.mp4", "/tmp//x.mp4", "/tmp/x.mp4/", "/",
            "/" + String(repeating: "a", count: 1021) + ".mp4",
        ]
        for path in bad {
            XCTAssertFalse(ScrcpyCommandBuilder.isValidRecordPath(path), path.debugDescription)
            XCTAssertThrowsError(try args(.camera(ScrcpyCameraOptions(recordPath: path))), path.debugDescription) {
                XCTAssertEqual($0 as? ScrcpyConfigError, .invalidValue("recordPath"))
            }
        }
        let good = [take, "/Volumes/My Drive/Take 1.MKV", "/tmp/clip.mkv", "/Users/me/Movies/Conduit/café — take.mp4"]
        for path in good {
            XCTAssertTrue(ScrcpyCommandBuilder.isValidRecordPath(path), path)
            XCTAssertNoThrow(try args(.camera(ScrcpyCameraOptions(recordPath: path))), path)
        }
    }

    /// A path with spaces stays one argument: nothing is ever split or shell-quoted.
    func testRecordPathIsOneArgument() throws {
        let path = "/Volumes/My Drive/Take 1 --no-control.mp4"
        let a = try args(.camera(ScrcpyCameraOptions(recordPath: path)))
        XCTAssertTrue(a.contains("--record=\(path)"))
        XCTAssertFalse(a.contains("--no-control"))
    }

    /// The Wi-Fi bridge adds an audio buffer only when the mic is played on the Mac.
    func testBridgeRecordingAudioBufferOnlyWithPlayback() throws {
        let quiet = try bridged(.camera(ScrcpyCameraOptions(recordPath: take, recordAudio: true)))
        XCTAssertTrue(quiet.contains("--audio-source=mic"))
        XCTAssertFalse(quiet.contains { $0.hasPrefix("--audio-buffer") })
        let playing = try bridged(.camera(ScrcpyCameraOptions(audioEnabled: true, recordPath: take, recordAudio: true)))
        XCTAssertTrue(playing.contains("--audio-buffer=150"))
    }

    func testCameraOptionsRecordingHelpers() {
        let o = ScrcpyCameraOptions(facing: .front, zoom: 2, recordPath: take, recordFormat: .mp4, recordAudio: true)
        XCTAssertTrue(o.isRecording)
        XCTAssertTrue(o.capturesAudio)
        XCTAssertFalse(o.playsAudio)
        let preview = o.previewOnly
        XCTAssertFalse(preview.isRecording)
        XCTAssertNil(preview.recordFormat)
        XCTAssertFalse(preview.recordAudio)
        XCTAssertEqual(preview.facing, .front)
        XCTAssertEqual(preview.zoom, 2)
        XCTAssertEqual(ScrcpyConfig(mode: .camera(o)).recordPath, take)
        XCTAssertEqual(ScrcpyConfig(mode: .screen(ScrcpyScreenOptions(recordPath: take))).recordPath, take)
        XCTAssertNil(ScrcpyConfig(mode: .desktop(ScrcpyDesktopOptions())).recordPath)
        XCTAssertNil(ScrcpyConfig(mode: .camera(preview)).recordPath)
    }

    // MARK: App windows

    func testAppWindow() throws {
        XCTAssertEqual(try args(.appWindow(ScrcpyAppWindowOptions(package: "com.spotify.music"))), [
            "--new-display", "--start-app=com.spotify.music", "--render-driver=metal",
        ])
        XCTAssertEqual(
            try args(.appWindow(ScrcpyAppWindowOptions(package: "org.a.b", width: 1080, height: 1920, dpi: 320))).first,
            "--new-display=1080x1920/320"
        )
        XCTAssertEqual(try args(.appWindow(ScrcpyAppWindowOptions(package: "org.a.b", dpi: 240))).first, "--new-display=/240")
        XCTAssertThrowsError(try args(.appWindow(ScrcpyAppWindowOptions(package: "org.a.b", width: 1080))))
    }

    /// "Continue here": nothing is started, and the app outlives its window. Always the phone's own size.
    func testAWindowForAnAppThatRunsAlready() throws {
        let all = try args(.appWindow(.continued(package: "org.a.b")))
        XCTAssertEqual(all.prefix(2), ["--new-display", "--no-vd-destroy-content"])
        XCTAssertFalse(all.contains { $0.hasPrefix("--start-app") || $0.contains("org.a.b") })
        // A keyboard the phone's screen does not have would start the app's page over.
        XCTAssertTrue(all.contains("--keyboard=sdk"))
        XCTAssertEqual([28, 29, 30, 31, 33, 34, 36].map { ScrcpyNeeds.canMoveRunningApps(sdk: $0) }, [false, false, true, false, false, true, true])
        XCTAssertTrue(ScrcpyNeeds.canMoveRunningApps(sdk: nil))
        XCTAssertFalse(try args(.appWindow(.conduitDefault(package: "org.a.b"))).contains("--no-vd-destroy-content"))
    }

    /// Apps tab › Open in Window: phone-sized display, G5 keyboard / IME / mouse, `Conduit · ` title.
    func testConduitAppWindowFlags() throws {
        let o = ScrcpyAppWindowOptions.conduitDefault(package: "com.spotify.music")
        let title = ConduitWindowTitle.appWindow(name: "Spotify", fallback: "com.spotify.music")
        XCTAssertEqual(try args(.appWindow(o), serial: "TESTSERIAL00001", title: title), [
            "--serial=TESTSERIAL00001",
            "--new-display", "--start-app=com.spotify.music", "--render-driver=metal",
            "--keyboard=uhid", "--mouse=sdk", "--mouse-bind=++++:bhsn", "--display-ime-policy=local",
            "--window-title=Conduit · Spotify",
        ])
        let a = try args(.appWindow(o))
        // The phone-sized display keeps vivo's launcher stable (CP2-1); audio still reaches the Mac.
        XCTAssertFalse(a.contains { $0.hasPrefix("--new-display=") })
        XCTAssertFalse(a.contains("--no-vd-system-decorations"))
        XCTAssertFalse(a.contains("--no-audio"))
        XCTAssertFalse(a.contains("--display-ime-policy=hide"), "K3 lost typed text")
    }

    /// Apps tab › Open in Landscape Window: a display as wide as the phone is tall, the rest as above.
    func testLandscapeAppWindow() throws {
        let landscape = try args(.appWindow(.landscape(package: "com.spotify.music", width: 2408, height: 1080)))
        let normal = try args(.appWindow(.conduitDefault(package: "com.spotify.music")))
        XCTAssertEqual(landscape.first, "--new-display=2408x1080")
        XCTAssertEqual(landscape.dropFirst(), normal.dropFirst())
    }

    func testAppWindowRejectsInvalidMouseBind() {
        var o = ScrcpyAppWindowOptions.conduitDefault(package: "com.a.b")
        for bad in ["", "++++:", "++b", "++++:bhsn:++++", "xxxx", "++++ --no-control"] {
            o.mouseBind = bad
            XCTAssertThrowsError(try args(.appWindow(o)), bad) {
                XCTAssertEqual($0 as? ScrcpyConfigError, .invalidValue("mouseBind"))
            }
        }
    }

    /// Over the Wi-Fi bridge the App Window keeps its own uhid keyboard (one `--keyboard`) and gets
    /// the jitter buffer.
    func testBridgeConduitAppWindowHasOneKeyboard() throws {
        let a = try bridged(.appWindow(.conduitDefault(package: "com.spotify.music")))
        XCTAssertEqual(a.filter { $0.hasPrefix("--keyboard") }, ["--keyboard=uhid"])
        XCTAssertTrue(a.contains("--video-buffer=50"))
        XCTAssertTrue(a.contains("--display-ime-policy=local"))
    }

    // MARK: Conduit window titles

    func testConduitWindowTitles() {
        XCTAssertEqual(ConduitWindowTitle.pcMode, "Conduit · PC Mode")
        XCTAssertEqual(ConduitWindowTitle.prefix, "Conduit \u{00B7} ")
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "Spotify", fallback: "com.spotify.music"), "Conduit · Spotify")
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "Google Maps", fallback: "x.y"), "Conduit · Google Maps")
        // Whitespace runs, tabs and line breaks collapse; the ends are trimmed.
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "  Google\n\tMaps \u{2028} Go\u{00A0}\u{00A0}Lite ", fallback: "x.y"),
                       "Conduit · Google Maps Go Lite")
        // Bidi overrides, zero-width and control characters are dropped.
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "\u{202E}Wh\u{200B}ats\u{7}App\u{2066}\u{FEFF}", fallback: "x.y"),
                       "Conduit · WhatsApp")
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "Café Ünïcode 日本語 🎵", fallback: "x.y"), "Conduit · Café Ünïcode 日本語 🎵")
    }

    func testConduitWindowTitleFallbacks() {
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "", fallback: "com.android.settings"), "Conduit · com.android.settings")
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: " \n\u{200B}\u{202E} ", fallback: "com.a.b"), "Conduit · com.a.b")
        XCTAssertEqual(ConduitWindowTitle.appWindow(name: "", fallback: "\u{0}"), "Conduit · App")
    }

    func testConduitWindowTitleIsCapped() throws {
        let long = ConduitWindowTitle.appWindow(name: String(repeating: "a", count: 200), fallback: "x.y")
        XCTAssertEqual(long, "Conduit · " + String(repeating: "a", count: 64) + "…")
        // Emoji sequences are capped by scalars too, so scrcpy's 128-scalar title cap never cuts one.
        let family = "👨‍👩‍👧‍👦"
        let emoji = ConduitWindowTitle.appWindow(name: String(repeating: family, count: 40), fallback: "x.y")
        XCTAssertTrue(emoji.hasSuffix("…"))
        XCTAssertLessThanOrEqual(emoji.unicodeScalars.count, 128)
        XCTAssertTrue(emoji.dropFirst(ConduitWindowTitle.prefix.count).dropLast().allSatisfy { String($0) == family })
        let built = try args(.appWindow(.conduitDefault(package: "com.a.b")), title: emoji)
        XCTAssertEqual(built.last, "--window-title=\(emoji)")
    }

    /// AeroSpace style `^Conduit · ` rules match PC Mode and every App Window.
    func testConduitWindowTitlesShareThePrefix() throws {
        let rule = try NSRegularExpression(pattern: "^Conduit · ")
        for title in [ConduitWindowTitle.pcMode,
                      ConduitWindowTitle.appWindow(name: "Settings", fallback: "com.android.settings"),
                      ConduitWindowTitle.appWindow(name: "", fallback: "com.a.b")] {
            XCTAssertNotNil(rule.firstMatch(in: title, range: NSRange(title.startIndex..., in: title)), title)
        }
    }

    func testAppWindowRejectsUnsafePackages() {
        for bad in ["", "com", "+com.a.b", "?spotify", "com.a.b --no-control", "com.a;reboot", "com..a", "com.9a", "../etc"] {
            XCTAssertThrowsError(try args(.appWindow(ScrcpyAppWindowOptions(package: bad))), bad) {
                XCTAssertEqual($0 as? ScrcpyConfigError, .invalidPackage)
            }
        }
    }

    func testWindowTitleIsSanitized() throws {
        let a = try args(.screen(ScrcpyScreenOptions()), title: "Phone\n\u{7}" + String(repeating: "x", count: 300))
        let title = try XCTUnwrap(a.last)
        XCTAssertTrue(title.hasPrefix("--window-title=Phonexx"))
        XCTAssertEqual(title.count, "--window-title=".count + 128)
    }

    // MARK: Wi-Fi bridge tuning

    private func bridged(_ mode: ScrcpyMode) throws -> [String] {
        try ScrcpyCommandBuilder.arguments(
            for: ScrcpyConfig(mode: mode, serial: "127.0.0.1:51234", windowTitle: "Phone").tunedForBridge()
        )
    }

    /// Untouched Balanced becomes the gentler Wi-Fi picture plus the bridge flags.
    func testBridgeMirrorUsesTheWifiPictureAndUhidKeyboard() throws {
        XCTAssertEqual(try bridged(.screen(.preset(.balanced))), [
            "--serial=127.0.0.1:51234",
            "--max-size=1600", "--max-fps=60", "--video-bit-rate=6000000", "--video-codec=h264",
            "--render-driver=metal",
            "--keyboard=uhid", "--video-buffer=50", "--audio-buffer=150",
            "--window-title=Phone",
        ])
    }

    /// A preset the user chose stays as it is on Wi-Fi, up to the Mirror's bit rate cap (A3).
    func testBridgeKeepsAChosenPresetWithinTheCaps() throws {
        let sharp = try bridged(.screen(.preset(.sharp)))
        XCTAssertTrue(sharp.contains("--video-codec=h265"))
        XCTAssertEqual(sharp.filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=16000000"])
        XCTAssertFalse(sharp.contains { $0.hasPrefix("--max-size") })
        var custom = ScrcpyScreenOptions.preset(.balanced)
        custom.bitRate = 40_000_000
        XCTAssertEqual(try bridged(.screen(custom)).filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=16000000"])
        let low = try bridged(.screen(.preset(.lowLatency)))
        XCTAssertTrue(low.contains("--video-bit-rate=4000000"))
        XCTAssertTrue(low.contains("--max-size=1280"))
    }

    // MARK: Route tuning per route and session kind (A3)

    private func tuned(_ mode: ScrcpyMode, route: ScrcpyRouteTuning.Route, serial: String = "127.0.0.1:51234") -> ScrcpyConfig {
        ScrcpyRouteTuning.apply(ScrcpyConfig(mode: mode, serial: serial, windowTitle: "Phone"), route: route)
    }

    private func pcModeOptions() -> ScrcpyDesktopOptions {
        ScrcpyDesktopOptions(width: 2928, height: 1744, dpi: 320, codec: .h264, bitRate: 16_000_000, maxFPS: 60,
                             windowFrame: ScrcpyWindowFrame(x: 0, y: 25, width: 1470, height: 876),
                             keyboard: .uhid, mouse: .sdk, imePolicy: .local, systemDecorations: false)
    }

    private func recordingCamera() -> ScrcpyCameraOptions {
        ScrcpyCameraOptions(aspectRatio: .sixteenByNine, maxSize: 3840, recordPath: "/tmp/take.mp4", recordAudio: true)
    }

    /// USB: every session kind is left byte-identical.
    func testUsbRouteChangesNothingForAnySessionKind() throws {
        let modes: [ScrcpyMode] = [
            .screen(.preset(.sharp)), .desktop(pcModeOptions()), .camera(recordingCamera()),
            .appWindow(.conduitDefault(package: "com.spotify.music")),
        ]
        for mode in modes {
            let config = ScrcpyConfig(mode: mode, serial: "0123456789ABCDEF", windowTitle: "Phone")
            XCTAssertEqual(ScrcpyRouteTuning.apply(config, route: .usb), config)
            XCTAssertEqual(try ScrcpyCommandBuilder.arguments(for: ScrcpyRouteTuning.apply(config, route: .usb)),
                           try ScrcpyCommandBuilder.arguments(for: config))
        }
    }

    func testRouteIsBridgeOnlyForBridgeSerials() {
        let isBridge: (String) -> Bool = { $0.hasPrefix("127.0.0.1:") }
        XCTAssertEqual(ScrcpyRouteTuning.route(forSerial: "127.0.0.1:51234", isBridgeSerial: isBridge), .bridge)
        XCTAssertEqual(ScrcpyRouteTuning.route(forSerial: "0123456789ABCDEF", isBridgeSerial: isBridge), .usb)
        XCTAssertEqual(ScrcpyRouteTuning.route(forSerial: nil, isBridgeSerial: isBridge), .usb)
    }

    /// Network cables on both ends: the picture as on USB up to 16 Mbit/s, the buffers of the bridge.
    func testCableKeepsTheChosenPictureAndTheBuffers() throws {
        let isBridge: (String) -> Bool = { $0.hasPrefix("127.0.0.1:") }
        XCTAssertEqual(ScrcpyRouteTuning.route(forSerial: "127.0.0.1:51234", isBridgeSerial: isBridge, wired: true), .cable)
        XCTAssertEqual(ScrcpyRouteTuning.route(forSerial: "0123456789ABCDEF", isBridgeSerial: isBridge, wired: true), .usb)

        let mirror = try ScrcpyCommandBuilder.arguments(for: tuned(.screen(.preset(.balanced)), route: .cable))
        for a in ["--max-size=1920", "--video-bit-rate=8000000", "--video-buffer=50"] { XCTAssertTrue(mirror.contains(a), a) }
        let desktop = try ScrcpyCommandBuilder.arguments(for: tuned(.desktop(pcModeOptions()), route: .cable))
        XCTAssertTrue(desktop.contains("--video-bit-rate=16000000"))
        XCTAssertEqual(desktop.filter { $0.hasPrefix("--video-buffer") },
                       try ScrcpyCommandBuilder.arguments(for: tuned(.desktop(pcModeOptions()), route: .bridge)).filter { $0.hasPrefix("--video-buffer") })
        let once = tuned(.desktop(pcModeOptions()), route: .cable)
        XCTAssertEqual(ScrcpyRouteTuning.apply(once, route: .cable), once)
    }

    func testTheSliderSaysWhatTheMirrorReallyGets() {
        var o = ScrcpyScreenOptions.preset(.balanced)
        XCTAssertNil(ScrcpyRouteTuning.bitRateNote(o, route: .usb))
        XCTAssertNil(ScrcpyRouteTuning.bitRateNote(o, route: .cable))
        XCTAssertTrue(ScrcpyRouteTuning.bitRateNote(o, route: .bridge)?.contains("6 Mbps over Wi-Fi") == true)
        o.bitRate = 12_000_000
        XCTAssertNil(ScrcpyRouteTuning.bitRateNote(o, route: .bridge))
        o.bitRate = 24_000_000
        XCTAssertNil(ScrcpyRouteTuning.bitRateNote(o, route: .usb))
        for route in [ScrcpyRouteTuning.Route.bridge, .cable] {
            XCTAssertTrue(ScrcpyRouteTuning.bitRateNote(o, route: route)?.contains("16 Mbps without USB") == true)
        }
    }

    /// Bridge Mirror: 16 Mbit/s at most, a 50 ms buffer, the phone's own resolution.
    func testBridgeMirrorIsCappedInBitRate() throws {
        var o = ScrcpyScreenOptions.preset(.sharp)
        o.maxSize = nil
        o.bitRate = nil
        let a = try ScrcpyCommandBuilder.arguments(for: tuned(.screen(o), route: .bridge))
        XCTAssertFalse(a.contains { $0.hasPrefix("--max-size") })
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=16000000"])
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-buffer") }, ["--video-buffer=50"])
    }

    /// Bridge PC Mode: the virtual display geometry is unchanged, only the bit rate is capped, and
    /// its buffer stays at least 50 ms (PC Mode's own 100 ms).
    func testBridgePcModeKeepsItsGeometry() throws {
        let usb = try ScrcpyCommandBuilder.arguments(for: tuned(.desktop(pcModeOptions()), route: .usb))
        let bridge = try ScrcpyCommandBuilder.arguments(for: tuned(.desktop(pcModeOptions()), route: .bridge))
        XCTAssertTrue(bridge.contains("--new-display=2928x1744/320"))
        XCTAssertEqual(bridge.filter { $0.hasPrefix("--new-display") }, usb.filter { $0.hasPrefix("--new-display") })
        XCTAssertEqual(bridge.filter { $0.hasPrefix("--window-") }, usb.filter { $0.hasPrefix("--window-") })
        XCTAssertFalse(bridge.contains { $0.hasPrefix("--max-size") })
        XCTAssertEqual(bridge.filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=8000000"])
        XCTAssertEqual(bridge.filter { $0.hasPrefix("--video-buffer") }, ["--video-buffer=100"])
        if case .desktop(let o) = tuned(.desktop(pcModeOptions()), route: .bridge).mode {
            XCTAssertEqual(o.width, 2928)
            XCTAssertEqual(o.height, 1744)
            XCTAssertEqual(o.dpi, 320)
        } else {
            XCTFail("PC Mode changed its mode")
        }
    }

    /// Bridge Camera (recording): resolution untouched, bit rate capped at 8 Mbit/s, 50 ms buffer.
    func testBridgeCameraRecordingKeepsItsResolution() throws {
        let config = tuned(.camera(recordingCamera()), route: .bridge)
        XCTAssertEqual(config.mode, .camera(recordingCamera()))
        let a = try ScrcpyCommandBuilder.arguments(for: config)
        XCTAssertEqual(a.filter { $0.hasPrefix("--max-size") }, ["--max-size=3840"])
        XCTAssertTrue(a.contains("--camera-ar=16:9"))
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=8000000"])
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-buffer") }, ["--video-buffer=50"])
    }

    /// Bridge App Window: capped and buffered, display size left alone.
    func testBridgeAppWindowIsCappedWithoutGeometryChange() throws {
        let o = ScrcpyAppWindowOptions(package: "com.spotify.music", width: 1080, height: 2408, dpi: 396, keyboard: .uhid)
        let a = try ScrcpyCommandBuilder.arguments(for: tuned(.appWindow(o), route: .bridge))
        XCTAssertTrue(a.contains("--new-display=1080x2408/396"))
        XCTAssertFalse(a.contains { $0.hasPrefix("--max-size") })
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-bit-rate") }, ["--video-bit-rate=8000000"])
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-buffer") }, ["--video-buffer=50"])
    }

    /// A tuning that asked for less buffer or more bit rate is raised / lowered to the bridge limits,
    /// and applying the tuning twice changes nothing.
    func testBridgeTuningEnforcesLimitsAndIsIdempotent() throws {
        var config = ScrcpyConfig(mode: .camera(ScrcpyCameraOptions()), serial: "127.0.0.1:51234",
                                  wifiTuning: ScrcpyWifiTuning(videoBufferMs: 10, maxBitRate: 20_000_000))
        config = ScrcpyRouteTuning.apply(config, route: .bridge)
        XCTAssertEqual(config.wifiTuning?.videoBufferMs, 50)
        XCTAssertEqual(config.wifiTuning?.maxBitRate, 8_000_000)
        for mode: ScrcpyMode in [.screen(.preset(.balanced)), .desktop(pcModeOptions()), .camera(recordingCamera())] {
            let once = tuned(mode, route: .bridge)
            XCTAssertEqual(ScrcpyRouteTuning.apply(once, route: .bridge), once)
        }
    }

    /// No audio, no audio buffer.
    func testBridgeSkipsTheAudioBufferWithoutAudio() throws {
        var o = ScrcpyScreenOptions.preset(.balanced)
        o.audioEnabled = false
        let a = try bridged(.screen(o))
        XCTAssertTrue(a.contains("--no-audio"))
        XCTAssertFalse(a.contains { $0.hasPrefix("--audio-buffer") })
    }

    /// PC Mode keeps one --video-buffer, the larger of its own 100 ms and the tuning.
    func testBridgePcModeHasExactlyOneVideoBuffer() throws {
        let a = try bridged(.desktop(ScrcpyDesktopOptions()))
        XCTAssertEqual(a.filter { $0.hasPrefix("--video-buffer") }, ["--video-buffer=100"])
        XCTAssertTrue(a.contains("--keyboard=uhid"))
        XCTAssertTrue(a.contains("--audio-buffer=150"))
    }

    /// PC Mode's own uhid keyboard is not repeated by the tuning, and 16 Mbit/s drops to 8 on Wi-Fi.
    func testBridgePcModeKeepsOneKeyboardAndCapsBitRate() throws {
        let a = try bridged(.desktop(ScrcpyDesktopOptions(codec: .h265, bitRate: 16_000_000, keyboard: .uhid)))
        XCTAssertEqual(a.filter { $0.hasPrefix("--keyboard") }, ["--keyboard=uhid"])
        XCTAssertTrue(a.contains("--video-bit-rate=8000000"))
        XCTAssertTrue(a.contains("--video-codec=h265"))
        let low = try bridged(.desktop(ScrcpyDesktopOptions(bitRate: 4_000_000)))
        XCTAssertTrue(low.contains("--video-bit-rate=4000000"))
    }

    func testBridgeAppWindowGetsKeyboardAndVideoBuffer() throws {
        let a = try bridged(.appWindow(ScrcpyAppWindowOptions(package: "com.spotify.music")))
        XCTAssertTrue(a.contains("--keyboard=uhid"))
        XCTAssertTrue(a.contains("--video-buffer=50"))
    }

    /// The camera source has no input, so no keyboard flag.
    func testBridgeCameraHasNoKeyboard() throws {
        let a = try bridged(.camera(ScrcpyCameraOptions()))
        XCTAssertFalse(a.contains { $0.hasPrefix("--keyboard") })
        XCTAssertTrue(a.contains("--video-buffer=50"))
    }

    /// USB sessions keep today's flags exactly.
    func testUsbHasNoTuning() throws {
        let a = try args(.screen(.preset(.balanced)))
        XCTAssertFalse(a.contains { $0.hasPrefix("--keyboard") || $0.hasPrefix("--audio-buffer") })
        XCTAssertFalse(a.contains { $0.hasPrefix("--video-buffer") })
    }

    func testTuningBuffersAreValidated() {
        let bad = ScrcpyConfig(mode: .screen(.preset(.balanced)),
                               wifiTuning: ScrcpyWifiTuning(videoBufferMs: 5000))
        XCTAssertThrowsError(try ScrcpyCommandBuilder.arguments(for: bad))
        let badAudio = ScrcpyConfig(mode: .screen(.preset(.balanced)),
                                    wifiTuning: ScrcpyWifiTuning(audioBufferMs: -1))
        XCTAssertThrowsError(try ScrcpyCommandBuilder.arguments(for: badAudio))
    }

    func testBridgeSerialIsAcceptedByTheBuilder() {
        XCTAssertTrue(ScrcpyCommandBuilder.isValidSerial("127.0.0.1:51234"))
    }

    // MARK: Sound without Opus

    func testAPhoneWithoutOpusSendsItsSoundAnotherWay() throws {
        func codecs(_ c: ScrcpyConfig) throws -> [String] {
            try ScrcpyCommandBuilder.arguments(for: c).filter { $0.hasPrefix("--audio-codec=") }
        }
        var c = ScrcpyConfig(mode: .screen(ScrcpyScreenOptions()))
        XCTAssertEqual(try codecs(c), [])
        c.avoidsOpus = true
        XCTAssertEqual(try codecs(c), ["--audio-codec=raw"])
        c.mode = .screen(ScrcpyScreenOptions(recordPath: "/tmp/a.mkv"))
        XCTAssertEqual(try codecs(c), ["--audio-codec=aac"])
        c.mode = .screen(ScrcpyScreenOptions(recordPath: "/tmp/a.mp4"))
        XCTAssertEqual(try codecs(c), ["--audio-codec=aac"])
        c.mode = .screen(ScrcpyScreenOptions(audioEnabled: false))
        XCTAssertEqual(try codecs(c), [])
        c.mode = .sound
        XCTAssertEqual(try codecs(c), ["--audio-codec=raw"])
    }

    // MARK: Software encoder

    func testASoftwareEncoderReplacesCodecSizeAndRate() throws {
        var c = ScrcpyConfig(mode: .screen(ScrcpyScreenOptions(maxSize: 1920, maxFPS: 60, codec: .h265)))
        let before = try ScrcpyCommandBuilder.arguments(for: c)
        c.videoEncoder = "OMX.google.h264.encoder"
        let args = try ScrcpyCommandBuilder.arguments(for: c)
        XCTAssertTrue(args.filter { $0.hasPrefix("--video-codec=") } == ["--video-codec=h264"])
        XCTAssertTrue(args.filter { $0.hasPrefix("--video-encoder=") } == ["--video-encoder=OMX.google.h264.encoder"])
        XCTAssertTrue(args.filter { $0.hasPrefix("--max-size=") } == ["--max-size=1024"])
        XCTAssertTrue(args.filter { $0.hasPrefix("--max-fps=") } == ["--max-fps=60"])
        XCTAssertTrue(!before.contains { $0.hasPrefix("--video-encoder") })
        // Smaller wishes stay.
        c.mode = .screen(ScrcpyScreenOptions(maxSize: 800, maxFPS: 24))
        let small = try ScrcpyCommandBuilder.arguments(for: c)
        XCTAssertTrue(small.contains("--max-size=800") && small.contains("--max-fps=24"))
        // PC Mode keeps its display; only the picture is smaller. Its small text needs the size more than the rate.
        c.mode = .desktop(ScrcpyDesktopOptions(width: 1920, height: 1080, dpi: 240, codec: .h264, maxFPS: 60))
        let desktop = try ScrcpyCommandBuilder.arguments(for: c)
        XCTAssertTrue(desktop.contains("--new-display=1920x1080/240") && desktop.contains("--max-size=1280")
            && desktop.contains("--max-fps=30"))
        XCTAssertTrue(desktop.filter { $0.hasPrefix("--video-codec=") }.count == 1)
        c.mode = .sound
        XCTAssertTrue(try !ScrcpyCommandBuilder.arguments(for: c).contains { $0.hasPrefix("--video-") })
        c.mode = .screen(ScrcpyScreenOptions())
        c.videoEncoder = "x --record=/tmp/a"
        XCTAssertThrowsError(try ScrcpyCommandBuilder.arguments(for: c))
    }
}
