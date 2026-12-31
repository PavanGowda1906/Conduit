import Foundation
import Testing
@testable import ConduitHelpers

struct SoundDevicesTests {
    private let mac = SoundDevice(id: "built-in", name: "Mac Speakers"), buds = SoundDevice(id: "AA:output", name: "Buds")

    /// The kinds are what macOS said on a real Mac, before and while a call had its microphone.
    @Test func aSpeakerIsNoMicrophone() {
        let microphone: UInt32 = 0x6D696372, headphones: UInt32 = 0x68647068, speaker: UInt32 = 0x73706B72
        #expect(SoundDevice.isMicrophone(inputs: [513], outputs: [], wasOne: false))
        #expect(!SoundDevice.isMicrophone(inputs: [headphones], outputs: [headphones], wasOne: false))
        #expect(!SoundDevice.isMicrophone(inputs: [0], outputs: [0], wasOne: false))
        #expect(!SoundDevice.isMicrophone(inputs: [0], outputs: [speaker], wasOne: false))
        // A virtual cable is both.
        #expect(SoundDevice.isMicrophone(inputs: [microphone, speaker], outputs: [speaker], wasOne: false))
        // A headset that calls both its ends the same.
        #expect(SoundDevice.isMicrophone(inputs: [0x402], outputs: [0x402], wasOne: true))
        #expect(!SoundDevice.isMicrophone(inputs: [], outputs: [speaker], wasOne: true))
    }

    @Test func nothingChosenFollowsTheMac() {
        let c = SoundDeviceChoice(all: [mac, buds], usual: mac)
        #expect(c.used == nil && c.name == "Mac Speakers" && !c.isMissing)
        #expect(c.usualTitle == "Same as macOS (Mac Speakers)" && c.goneLine("plays on") == nil)
        #expect(SoundDeviceChoice().name == "None" && SoundDeviceChoice().usualTitle == "Same as macOS")
    }

    @Test func aMissingOneIsKeptForLater() {
        var c = SoundDeviceChoice(all: [mac, buds], usual: mac, wanted: buds)
        #expect(c.used == buds && c.name == "Buds")
        c.all = [mac]
        #expect(c.isMissing && c.used == nil && c.name == "Mac Speakers" && c.missingTitle == "Buds, not connected")
        #expect(c.goneLine("plays on") == "Buds is not connected, so the call plays on Mac Speakers")
        c.all = [buds, mac]
        #expect(c.used == buds && c.missingTitle == nil)
    }

    @Test func theMacsOwnHaveAShortName() {
        let own = SoundDevice(id: "x", name: "Built-in Microphone", isOwn: true)
        #expect(own.short == "This Mac" && buds.short == "Buds")
        #expect(SoundDeviceChoice(all: [own, buds], usual: own).short == "This Mac" && SoundDeviceChoice().short == "None")
        #expect(SoundDeviceChoice(all: [own], usual: own).usualTitle == "Same as macOS (Built-in Microphone)")
    }

    /// A device can get another name in macOS; it stays the same one.
    @Test func goesByTheIdentityNotTheName() {
        let c = SoundDeviceChoice(all: [mac, SoundDevice(id: buds.id, name: "New name")], usual: mac, wanted: buds)
        #expect(c.name == "New name" && !c.isMissing)
    }

    @Test func tellsFineTuneTheSame() throws {
        #expect(buds.fineTune(app: "com.conduit.mac")?.absoluteString == "finetune://set-device?app=com.conduit.mac&device=AA:output")
        // A name with signs of its own stays one value.
        let odd = SoundDevice(id: "a&app=b #1", name: "Odd"), url = try #require(odd.fineTune(app: "c"))
        #expect(URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems == [URLQueryItem(name: "app", value: "c"), URLQueryItem(name: "device", value: odd.id)])
    }

    @Test func whatIsSavedComesBack() {
        #expect(SoundDevice(saved: buds.saved) == buds)
        #expect(SoundDevice(saved: nil) == nil && SoundDevice(saved: ["a"]) == nil && SoundDevice(saved: ["", "b"]) == nil)
    }
}
