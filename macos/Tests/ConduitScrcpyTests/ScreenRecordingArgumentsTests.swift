import Testing
@testable import ConduitScrcpy

@Suite struct ScreenRecordingArgumentsTests {
    private func args(_ config: ScrcpyConfig) throws -> [String] { try ScrcpyCommandBuilder.arguments(for: config) }

    @Test func aRecordingAddsOnlyWhatItNeeds() throws {
        let plain = ScrcpyScreenOptions.preset(.balanced)
        var mp4 = plain
        mp4.recordPath = "/tmp/a.mp4"
        #expect(try args(ScrcpyConfig(mode: .screen(mp4))) == args(ScrcpyConfig(mode: .screen(plain))) + ["--record=/tmp/a.mp4", "--audio-codec=aac"])
        var mkv = plain
        mkv.recordPath = "/tmp/a.mkv"
        #expect(try args(ScrcpyConfig(mode: .screen(mkv))) == args(ScrcpyConfig(mode: .screen(plain))) + ["--record=/tmp/a.mkv"])
        mp4.audioEnabled = false
        #expect(try !args(ScrcpyConfig(mode: .screen(mp4))).contains { $0.hasPrefix("--audio-codec") })
    }

    @Test func theCameraAsksForWhatItAlwaysDid() throws {
        func camera(_ q: CameraQuality, _ route: ScrcpyRouteTuning.Route = .usb) throws -> [String] {
            let o = ScrcpyCameraOptions(maxSize: q.maxSize, bitRate: q.bitRate)
            return try args(ScrcpyRouteTuning.apply(ScrcpyConfig(mode: .camera(o)), route: route))
        }
        #expect(CameraQuality(saved: nil) == .fhd && CameraQuality(saved: "4k") == .fhd && CameraQuality(saved: "max") == .max)
        #expect(try camera(.fhd) == args(ScrcpyConfig(mode: .camera(ScrcpyCameraOptions(maxSize: 1920)))))
        #expect(try camera(.fhd).filter { $0.hasPrefix("--video-bit-rate") } == [])
        let max = try camera(.max)
        #expect(max.contains("--max-size=2560") && max.contains("--video-bit-rate=16000000"))
        // Over Wi-Fi never more than the bridge carries, and only one bit rate.
        #expect(try camera(.max, .bridge).filter { $0.hasPrefix("--video-bit-rate") } == ["--video-bit-rate=8000000"])
        #expect(try camera(.saver, .bridge).filter { $0.hasPrefix("--video-bit-rate") } == ["--video-bit-rate=2000000"])
        #expect(try camera(.fhd, .bridge).filter { $0.hasPrefix("--video-bit-rate") } == ["--video-bit-rate=8000000"])
    }
}
