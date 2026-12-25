import Foundation
import Testing
@testable import ConduitHelpers

@Suite struct PhoneRosterTests {
    private let t0 = Date(timeIntervalSince1970: 1_000_000)

    private func vivo(serial: String? = "VIVO1") -> PhoneRoster {
        var r = PhoneRoster()
        r.paired(peerId: "vivo", name: "V2437", usbSerial: serial, lanHost: "192.168.1.4", inUse: true)
        return r
    }

    @Test func theFirstPhoneIsTheOneInUse() {
        let r = vivo()
        #expect(r.phones.map(\.peerId) == ["vivo"])
        #expect(r.inUse?.name == "V2437")
        #expect(r.inUse?.lastLanHost == "192.168.1.4")
    }

    @Test func anotherPhoneIsAddedAndTheOneInUseStays() {
        var r = vivo()
        let step1 = r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        #expect(step1 == [])
        #expect(r.phones.map(\.peerId) == ["vivo", "poco"])
        #expect(r.inUse?.peerId == "vivo")
        let step2 = r.activate("poco")
        #expect(step2)
        #expect(r.inUse?.peerId == "poco")
        let step3 = r.activate("nobody")
        #expect(!step3)
        #expect(r.inUse?.peerId == "poco")
    }

    /// The same hardware under a new peer id (the phone app was reinstalled): one entry, in its place.
    @Test func theSameSerialReplacesItsOldEntry() {
        var r = vivo()
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        let step4 = r.paired(peerId: "vivo2", name: "V2437", usbSerial: "VIVO1", lanHost: nil, inUse: true)
        #expect(step4 == ["vivo"])
        #expect(r.phones.map(\.peerId) == ["vivo2", "poco"])
        #expect(r.inUse?.peerId == "vivo2")
    }

    @Test func replacingThePhoneInUseKeepsItInUse() {
        var r = vivo()
        let step5 = r.paired(peerId: "vivo2", name: "V2437", usbSerial: "VIVO1", lanHost: nil, inUse: false)
        #expect(step5 == ["vivo"])
        #expect(r.inUse?.peerId == "vivo2")
    }

    @Test func pairingTheSamePhoneAgainUpdatesIt() {
        var r = vivo()
        let step6 = r.paired(peerId: "vivo", name: "My vivo", usbSerial: nil, lanHost: nil, inUse: true)
        #expect(step6 == [])
        #expect(r.phones == [PairedPhone(peerId: "vivo", name: "My vivo", usbSerial: "VIVO1", lastLanHost: "192.168.1.4")])
    }

    /// A name alone never replaces a phone; it is only worth a question.
    @Test func aPhoneWithTheSameNameIsOnlyAGuess() {
        var r = vivo(serial: nil)
        let step7 = r.paired(peerId: "vivo2", name: "v2437 ", usbSerial: "X", lanHost: nil, inUse: false)
        #expect(step7 == [])
        #expect(r.likelySame(as: "vivo2")?.peerId == "vivo")
        // Two different serials are two phones.
        var two = vivo()
        two.paired(peerId: "other", name: "V2437", usbSerial: "VIVO2", lanHost: nil, inUse: false)
        #expect(two.likelySame(as: "other") == nil)
        let step8 = r.merge(old: "vivo", into: "vivo2")
        #expect(step8)
        #expect(r.phones.map(\.peerId) == ["vivo2"])
        #expect(r.inUse?.peerId == "vivo2")
        #expect(r.inUse?.lastLanHost == "192.168.1.4", "what was known about it is kept")
    }

    @Test func unpairingOnePhoneLeavesTheOthers() {
        var r = vivo()
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        r.paired(peerId: "sam", name: "Samsung", usbSerial: "SAM1", lanHost: nil, inUse: false)
        r.seen("poco", at: t0)
        r.seen("sam", at: t0 + 60)
        r.remove("poco")
        #expect(r.phones.map(\.peerId) == ["vivo", "sam"])
        #expect(r.inUse?.peerId == "vivo")
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        // The one in use goes: the one seen last takes over.
        r.remove("vivo")
        #expect(r.inUse?.peerId == "sam")
        r.remove("sam")
        r.remove("poco")
        #expect(r.phones.isEmpty && r.inUse == nil)
    }

    // MARK: The cable

    @Test func withOnePhoneNothingAboutTheCableChanges() {
        #expect(vivo(serial: nil).usbRule == .init(known: nil, foreign: [], strict: false))
        #expect(vivo().usbRule == .init(known: "VIVO1", foreign: [], strict: false))
    }

    @Test func withSeveralPhonesTheOthersSerialsAreForeign() {
        var r = vivo()
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        r.paired(peerId: "sam", name: "Samsung", usbSerial: nil, lanHost: nil, inUse: false)
        #expect(r.usbRule == .init(known: "VIVO1", foreign: ["POCO1"], strict: true))
        r.activate("sam")
        #expect(r.usbRule == .init(known: nil, foreign: ["POCO1", "VIVO1"], strict: true))
    }

    @Test func aSerialBelongsToOnePhoneOnly() {
        var r = vivo()
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: nil, lanHost: nil, inUse: false)
        let step9 = r.proveSerial("VIVO1", for: "poco")
        #expect(step9)
        #expect(r.phones.map(\.usbSerial) == [nil, "VIVO1"])
        let step10 = r.proveSerial("VIVO1", for: "poco")
        #expect(!step10, "nothing new")
        let step11 = r.proveSerial("", for: "poco")
        #expect(!step11)
        let step12 = r.proveSerial("127.0.0.1:5000", for: "poco")
        #expect(!step12, "a bridge is not a cable")
        #expect(r.phones.map(\.usbSerial) == [nil, "VIVO1"])
    }

    /// The serial a phone reports over Wi-Fi recognises it on the cable, but never rules it out:
    /// on some ROMs the two differ.
    @Test func aReportedSerialRecognisesThePhone() {
        var r = vivo(serial: nil)
        let changed = r.reportedSerial("VIVO1", for: "vivo")
        #expect(changed)
        #expect(r.owner(of: .refused("VIVO1")) == .inUse)
        #expect(r.usbRule == .init(known: nil, foreign: [], strict: true))
        let replaced = r.paired(peerId: "vivo2", name: "V2437", usbSerial: "VIVO1", lanHost: nil, inUse: false)
        #expect(replaced == ["vivo"], "plugged in, it is the same phone")
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: nil, lanHost: nil, inUse: true)
        #expect(r.usbRule == .init(known: nil, foreign: ["VIVO1"], strict: true))
    }

    /// adb may only address a phone that is certainly the one in use.
    @Test func adbReachesOnlyThePhoneInUse() {
        var two = vivo(serial: nil)
        two.paired(peerId: "poco", name: "POCO M3", usbSerial: nil, lanHost: nil, inUse: false)
        for r in [vivo(), vivo(serial: nil), two] {
            #expect(r.addressable(.mine("A")) == "A")
            for cable in [UsbCableState.other("A"), .refused("A"), .several, .absent, .unknown] {
                #expect(r.addressable(cable) == nil)
            }
        }
        #expect(vivo(serial: nil).addressable(.unproven("A")) == "A", "one phone, nothing known about it: as always")
        #expect(two.addressable(.unproven("A")) == nil)
    }

    /// One phone is paired and used over Wi-Fi; another one is plugged in. Before its key was even
    /// tried, it must not pass for the phone in use.
    @Test func aNewPhoneOnTheCableNeverPassesForTheKnownOne() {
        var r = vivo(serial: nil)
        r.reportedSerial("VIVO1", for: "vivo")
        #expect(r.addressable(.unproven("NEW1")) == nil)
        #expect(r.addressable(.unproven("VIVO1")) == "VIVO1")
        #expect(r.usbRule.strict)
        #expect(vivo().addressable(.unproven("NEW1")) == nil)
    }

    @Test func whoIsOnTheCable() {
        var r = vivo()
        r.paired(peerId: "poco", name: "POCO M3", usbSerial: "POCO1", lanHost: nil, inUse: false)
        #expect(r.owner(of: .mine("VIVO1")) == .inUse)
        #expect(r.owner(of: .refused("VIVO1")) == .inUse, "its key changed, it is still that phone")
        #expect(r.owner(of: .other("POCO1")) == .stored("poco"))
        #expect(r.owner(of: .other("NEW1")) == .stranger)
        #expect(r.owner(of: .refused("NEW1")) == .stranger)
        #expect(r.owner(of: .unproven("NEW1")) == .undecided)
        #expect(r.owner(of: .absent) == .undecided)
    }

    // MARK: Storage

    @Test func survivesStorageAndIgnoresWhatItCannotRead() throws {
        let name = "PhoneRosterTests.\(UUID().uuidString)"
        let d = try #require(UserDefaults(suiteName: name))
        defer { d.removePersistentDomain(forName: name) }
        #expect(PhoneRoster.load(from: d).phones.isEmpty)
        var r = vivo()
        r.seen("vivo", at: t0)
        r.setWireless(.init(serialNo: "VIVO1", port: 5555, userDisarmed: true, portPersistent: false), for: "vivo")
        r.save(to: d)
        #expect(PhoneRoster.load(from: d) == r)
        d.set(Data("junk".utf8), forKey: DefaultsKey.pairedPhones.rawValue)
        #expect(PhoneRoster.load(from: d) == PhoneRoster())
    }

    /// The first start of this build, or a phone paired by an older build after going back to it.
    @Test func adoptsThePhoneAnOlderBuildStored() {
        var r = PhoneRoster()
        let step13 = r.adopt(peerId: "vivo", name: "V2437", lanHost: "192.168.1.4")
        #expect(step13)
        #expect(r.inUse == PairedPhone(peerId: "vivo", name: "V2437", lastLanHost: "192.168.1.4"))
        r.proveSerial("VIVO1", for: "vivo")
        let step14 = r.adopt(peerId: "vivo", name: "V2437", lanHost: nil)
        #expect(!step14, "known already")
        #expect(r.inUse?.usbSerial == "VIVO1")
        let step15 = r.adopt(peerId: "poco", name: "POCO M3", lanHost: nil)
        #expect(step15)
        #expect(r.phones.count == 2 && r.inUse?.peerId == "poco")
    }
}
