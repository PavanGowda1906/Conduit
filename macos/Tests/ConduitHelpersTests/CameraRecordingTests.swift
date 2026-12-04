import ConduitHelpers
import Foundation
import Testing

@Suite struct CameraRecordingPlannerTests {
    /// 2025-12-04 06:15:30 UTC.
    private let date = Date(timeIntervalSince1970: 1_764_828_930)
    private let utc = TimeZone(identifier: "UTC")!

    @Test func baseNameIsTimestampedAndZeroPadded() {
        #expect(CameraRecordingPlanner.baseName(for: date, timeZone: utc) == "Conduit-Camera-2025-12-04-061530")
        let kolkata = TimeZone(identifier: "Asia/Kolkata")!
        #expect(CameraRecordingPlanner.baseName(for: date, timeZone: kolkata) == "Conduit-Camera-2025-12-04-114530")
        let newYear = Date(timeIntervalSince1970: 1_735_689_601) // 2025-01-01 00:00:01 UTC
        #expect(CameraRecordingPlanner.baseName(for: newYear, timeZone: utc) == "Conduit-Camera-2025-01-01-000001")
    }

    @Test func fileNameUsesTheFormatsExtension() {
        #expect(CameraRecordingPlanner.fileName(for: date, format: .mp4, timeZone: utc) { _ in false }
            == "Conduit-Camera-2025-12-04-061530.mp4")
        #expect(CameraRecordingPlanner.fileName(for: date, format: .mkv, timeZone: utc) { _ in false }
            == "Conduit-Camera-2025-12-04-061530.mkv")
    }

    @Test func collisionsGetANumberedSuffix() {
        let taken: Set = ["Conduit-Camera-2025-12-04-061530.mp4", "Conduit-Camera-2025-12-04-061530-2.mp4"]
        var asked: [String] = []
        let name = CameraRecordingPlanner.fileName(for: date, format: .mp4, timeZone: utc) {
            asked.append($0)
            return taken.contains($0)
        }
        #expect(name == "Conduit-Camera-2025-12-04-061530-3.mp4")
        #expect(asked == [
            "Conduit-Camera-2025-12-04-061530.mp4", "Conduit-Camera-2025-12-04-061530-2.mp4",
            "Conduit-Camera-2025-12-04-061530-3.mp4",
        ])
        // An MKV with the same stamp does not block an MP4.
        #expect(CameraRecordingPlanner.fileName(for: date, format: .mp4, timeZone: utc) {
            $0 == "Conduit-Camera-2025-12-04-061530.mkv"
        } == "Conduit-Camera-2025-12-04-061530.mp4")
        #expect(CameraRecordingPlanner.fileName(for: date, format: .mp4, timeZone: utc) { _ in true } == nil)
    }

    @Test func elapsedReadout() {
        let cases: [(TimeInterval, String)] = [
            (0, "00:00"), (5.9, "00:05"), (65, "01:05"), (599, "09:59"), (3599, "59:59"),
            (3600, "1:00:00"), (37_230, "10:20:30"), (-3, "00:00"), (.nan, "00:00"), (.infinity, "00:00"),
        ]
        for (seconds, text) in cases {
            #expect(CameraRecordingPlanner.formatElapsed(seconds) == text, "\(seconds)")
        }
    }

    @Test func liveSizeReadout() {
        #expect(CameraRecordingPlanner.formatLiveSize(0) == "0.0 MB")
        #expect(CameraRecordingPlanner.formatLiveSize(3_565_158) == "3.4 MB")
        #expect(CameraRecordingPlanner.formatLiveSize(1_073_741_824) == "1.00 GB")
        #expect(CameraRecordingPlanner.formatLiveSize(1_288_490_189) == "1.20 GB")
    }

    @Test func directoryDefaultsToMoviesConduit() {
        let movies = URL(fileURLWithPath: "/Users/me/Movies", isDirectory: true)
        #expect(CameraRecordingPlanner.defaultDirectory(moviesDirectory: movies).path == "/Users/me/Movies/Conduit")
        #expect(CameraRecordingPlanner.directory(for: CameraRecordingSettings(), moviesDirectory: movies).path
            == "/Users/me/Movies/Conduit")
        let chosen = CameraRecordingSettings(directoryPath: "/Volumes/Footage/Phone")
        #expect(CameraRecordingPlanner.directory(for: chosen, moviesDirectory: movies).path == "/Volumes/Footage/Phone")
        let unusable = CameraRecordingSettings(directoryPath: "relative/folder")
        #expect(CameraRecordingPlanner.directory(for: unusable, moviesDirectory: movies).path == "/Users/me/Movies/Conduit")
    }

    @Test func usableDirectoryPaths() {
        for good in ["/Users/me/Movies/Conduit", "/Volumes/My Drive/Phone Clips", "/tmp", "/Users/me/Movies/Conduit/"] {
            #expect(CameraRecordingPlanner.isUsableDirectoryPath(good), "\(good)")
        }
        let tooLong = "/" + String(repeating: "a", count: 900)
        for bad in ["", "relative", "~/Movies", "/tmp/../etc", "/tmp/./x", "/tmp/a\nb", "/tmp/a\u{0}b", tooLong] {
            #expect(!CameraRecordingPlanner.isUsableDirectoryPath(bad), "\(bad.debugDescription)")
        }
    }
}

@Suite struct CameraRecordingSettingsTests {
    @Test func defaultsAreMp4WithPhoneMicInMovies() {
        let s = CameraRecordingSettings()
        #expect(s.format == .mp4)
        #expect(s.includeMicrophone)
        #expect(s.directoryPath == nil)
        #expect(CameraRecordingFormat.allCases.map(\.title) == ["MP4", "MKV"])
        #expect(CameraRecordingFormat.mkv.fileExtension == "mkv")
    }

    @Test func codableRoundTrip() throws {
        let s = CameraRecordingSettings(directoryPath: "/Volumes/Footage", format: .mkv, includeMicrophone: false)
        let data = try JSONEncoder().encode(s)
        #expect(try JSONDecoder().decode(CameraRecordingSettings.self, from: data) == s)
    }

    /// A damaged or older entry falls back field by field instead of failing.
    @Test func decodingIsTolerant() throws {
        func decode(_ json: String) throws -> CameraRecordingSettings {
            try JSONDecoder().decode(CameraRecordingSettings.self, from: Data(json.utf8))
        }
        #expect(try decode("{}") == CameraRecordingSettings())
        #expect(try decode(#"{"format":"avi","includeMicrophone":false}"#)
            == CameraRecordingSettings(format: .mp4, includeMicrophone: false))
        #expect(try decode(#"{"directoryPath":"relative","format":"mkv"}"#) == CameraRecordingSettings(format: .mkv))
        #expect(try decode(#"{"directoryPath":"/a/../b"}"#).directoryPath == nil)
        #expect(try decode(#"{"directoryPath":42,"includeMicrophone":"yes"}"#) == CameraRecordingSettings())
    }

    @Test func storePersistsInUserDefaults() throws {
        let suite = "conduit.tests.cameraRecording.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let store = CameraRecordingStore(defaults: defaults)
        #expect(store.load() == CameraRecordingSettings())

        let chosen = CameraRecordingSettings(directoryPath: "/Volumes/Footage", format: .mkv, includeMicrophone: false)
        store.save(chosen)
        #expect(CameraRecordingStore(defaults: defaults).load() == chosen)
        #expect(defaults.data(forKey: CameraRecordingStore.defaultsKey) != nil)

        defaults.set(Data("not json".utf8), forKey: CameraRecordingStore.defaultsKey)
        #expect(store.load() == CameraRecordingSettings())
    }
}
