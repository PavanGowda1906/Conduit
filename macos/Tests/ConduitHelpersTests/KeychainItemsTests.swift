import Foundation
import Testing
@testable import ConduitHelpers

/// The real login Keychain, under a service name of its own: never the app's items.
@Suite(.serialized) struct KeychainItemsTests {
    private let service = "com.conduit.tests.\(UUID().uuidString)"

    @Test func keepsOneSecretPerAccountAndRemovesThem() throws {
        let k = KeychainItems(service: service)
        defer { for a in ["a", "b"] { try? k.remove(a) } }
        #expect(try k.read("a") == nil)
        #expect(try k.tag("a") == nil)
        try k.write("a", Data([1, 2, 3]), tag: "")
        try k.write("b", Data([4]), tag: "")
        #expect(try k.tag("a") == "")
        try k.write("a", Data([5, 6]), tag: "note")
        #expect(try k.read("a") == Data([5, 6]))
        #expect(try k.tag("a") == "note")
        try k.remove("a")
        try k.remove("a")
        #expect(try k.read("a") == nil)
        #expect(try k.read("b") == Data([4]))
    }

    /// What the first start of this build does with the pairing an older build stored.
    @Test func movesAnOlderPairingAndSwitchesOnTheRealKeychain() throws {
        let k = KeychainItems(service: service)
        defer { for a in ["paired-device"] + PhoneVault.slots { try? k.remove(a) } }
        func payload(_ peer: String, _ key: UInt8) throws -> Data {
            try PairingSecretPayload.encode(sessionKey: Data(repeating: key, count: 32), peerId: peer, deviceName: peer)
        }
        try k.write("paired-device", try payload("vivo", 1), tag: "")
        let v = PhoneVault(items: k)
        #expect(try v.current(expected: nil)?.sessionKey == Data(repeating: 1, count: 32))
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        #expect(try v.use("poco").sessionKey == Data(repeating: 2, count: 32))
        #expect(try v.current(expected: "poco")?.peerId == "poco")
        #expect(try v.use("vivo").sessionKey == Data(repeating: 1, count: 32))
        try v.remove("poco")
        #expect(throws: PhoneVault.VaultError.self) { try v.use("poco") }
        #expect(try v.current(expected: "vivo")?.peerId == "vivo")
    }
}
