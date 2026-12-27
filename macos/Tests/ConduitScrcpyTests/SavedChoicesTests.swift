import Foundation
import Testing
@testable import ConduitScrcpy

@Suite struct SavedChoicesTests {
    /// As UserDefaults hands it back, not as it was put in.
    private func stored(_ value: [String: Any]) throws -> [String: Any] {
        let suite = "conduit.tests.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        defaults.set(value, forKey: "x")
        return try #require(defaults.dictionary(forKey: "x"))
    }

    @Test func theMirrorComesBackAsItWas() throws {
        var o = ScrcpyScreenOptions.preset(.sharp)
        o.maxFPS = 120
        o.bitRate = 20_000_000
        o.rotationLock = .locked(degrees: 270)
        o.audioEnabled = false
        o.stayAwake = true
        o.screenOff = true
        o.alwaysOnTop = true
        o.borderless = true
        o.flexDisplay = true
        let choices = SavedMirrorChoices(preset: .sharp, options: o)
        #expect(try SavedMirrorChoices(saved: stored(choices.saved)) == choices)
        #expect(o.maxSize == nil, "Native is a choice too")
        o.maxSize = 800
        o.maxFPS = nil
        o.rotationLock = .initial
        let other = SavedMirrorChoices(preset: .lowLatency, options: o)
        #expect(try SavedMirrorChoices(saved: stored(other.saved)) == other)
    }

    @Test func nothingSavedIsBalanced() {
        let fresh = SavedMirrorChoices(saved: nil)
        #expect(fresh.preset == .balanced && fresh.options == .preset(.balanced))
        #expect(SavedMirrorChoices(saved: SavedMirrorChoices(preset: nil, options: .preset(.balanced)).saved) == fresh)
    }

    @Test func junkCountsForItselfOnly() throws {
        let junk: [String: Any] = ["preset": "sharp", "maxSize": 77, "maxFPS": "60", "mbps": 900, "codec": "av1", "rotation": "45",
                                   "sound": "no", "stayAwake": 1, "borderless": true]
        let read = try SavedMirrorChoices(saved: stored(junk))
        var wanted = ScrcpyScreenOptions.preset(.sharp)
        wanted.bitRate = 24_000_000
        wanted.borderless = true
        #expect(read == SavedMirrorChoices(preset: .sharp, options: wanted))
        #expect(SavedMirrorChoices(saved: ["preset": "wifi"]).preset == .balanced)
        #expect(SavedMirrorChoices(saved: ["preset": 3, "maxSize": true, "mbps": Double.nan]) == SavedMirrorChoices(saved: nil))
        #expect(SavedMirrorChoices(saved: ["mbps": 0]).options.bitRate == 4_000_000)
    }

    /// "Balanced" is only marked while the values are Balanced's.
    @Test func aPresetIsNamedOnlyWhileItsValuesAreInUse() {
        for preset in [ScrcpyQualityPreset.balanced, .sharp, .lowLatency] {
            #expect(ScrcpyScreenOptions.preset(preset).matchingPreset == preset)
        }
        var o = ScrcpyScreenOptions.preset(.balanced)
        o.bitRate = 12_000_000
        #expect(o.matchingPreset == nil)
        o.bitRate = 8_000_000
        o.alwaysOnTop = true
        #expect(o.matchingPreset == .balanced)
    }

    @Test func aRecordingsPathAndTheRendererAreNotKept() {
        var o = ScrcpyScreenOptions.preset(.balanced)
        o.recordPath = "/tmp/a.mp4"
        o.renderDriver = .software
        let saved = SavedMirrorChoices(preset: .balanced, options: o).saved
        #expect(!saved.values.contains { ($0 as? String)?.contains("/tmp") == true || $0 as? String == "software" })
        #expect(SavedMirrorChoices(saved: saved).options == .preset(.balanced))
    }

    @Test func theCameraComesBackAsItWas() throws {
        for shape in [nil, ScrcpyCameraAspectRatio.sensor, .fourByThree, .sixteenByNine] {
            let c = SavedCameraChoices(facing: .front, angle: "90", aspectRatio: shape, zoom: 2.25)
            #expect(try SavedCameraChoices(saved: stored(c.saved)) == c)
        }
        let plain = SavedCameraChoices(facing: .back, angle: nil, aspectRatio: nil, zoom: nil)
        #expect(SavedCameraChoices(saved: nil) == plain && SavedCameraChoices(saved: plain.saved) == plain)
        #expect(SavedCameraChoices(saved: ["lens": "side", "angle": "45", "shape": "1:1", "zoom": "2"]) == plain)
        #expect(SavedCameraChoices(saved: ["zoom": Double.infinity, "angle": 90]) == plain)
        #expect(SavedCameraChoices(saved: ["zoom": 0.2]).zoom == nil && SavedCameraChoices(saved: ["zoom": 40]).zoom == 5)
    }
}
