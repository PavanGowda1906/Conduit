import XCTest
@testable import ConduitScrcpy

final class ScrcpyCommandBuilderTests: XCTestCase {
    private func args(_ mode: ScrcpyMode, serial: String? = nil, title: String? = nil) throws -> [String] {
        try ScrcpyCommandBuilder.arguments(for: ScrcpyConfig(mode: mode, serial: serial, windowTitle: title))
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
}
