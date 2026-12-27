import Foundation
import Testing
@testable import ConduitHelpers

/// Who a Bonjour record belongs to, and asking macOS to check it.
@Suite struct PhoneAnnouncementTests {
    private func peer(_ txt: [String: String]) -> String? {
        LanEndpointHelpers.announcedPeer(txt, ownerOfTag: { ["0123456789abcdef": "a", "fedcba9876543210": "b"][$0] })
    }

    @Test func aTagBelongsToThePhoneWhoseKeyMadeIt() {
        #expect(peer(["v": "3", "t": "0123456789abcdef"]) == "a")
        #expect(peer(["v": "3", "t": "fedcba9876543210"]) == "b")
        #expect(peer(["v": "3", "t": "0000000000000000"]) == nil, "a stranger's phone")
        #expect(peer(["v": "3", "t": "short"]) == nil)
        #expect(peer(["v": "2", "t": "0123456789abcdef"]) == nil)
        #expect(peer(["v": "3", "id": "c"]) == "c", "an older phone app says its id")
        #expect(peer(["v": "3", "id": ""]) == nil && peer([:]) == nil)
    }

    @Test func aRecordIsNamedInLabels() {
        let data = LanEndpointHelpers.ptrRecordData(name: "My Phone.1", type: "_conduit._tcp", domain: "local.")
        let expected: [UInt8] = [10] + Array("My Phone.1".utf8) + [8] + Array("_conduit".utf8) + [4] + Array("_tcp".utf8)
            + [5] + Array("local".utf8) + [0]
        #expect(data == expected)
        #expect(LanEndpointHelpers.ptrRecordData(name: "", type: "_conduit._tcp", domain: "local") == nil)
        #expect(LanEndpointHelpers.ptrRecordData(name: String(repeating: "x", count: 64), type: "_a._tcp", domain: "local") == nil)
    }
}
