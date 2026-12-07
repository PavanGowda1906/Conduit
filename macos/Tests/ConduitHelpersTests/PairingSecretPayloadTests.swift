import Foundation
import Testing
@testable import ConduitHelpers

/// F-02. Never touches the Keychain: payloads are built by hand and UserDefaults is a throwaway suite.
@Suite struct PairingSecretPayloadTests {
    private static let key = Data((0..<32).map { UInt8($0) })

    private static func le16(_ v: Int) -> [UInt8] { [UInt8(v & 0xFF), UInt8((v >> 8) & 0xFF)] }

    /// Builds a payload the way older builds wrote it.
    private static func legacyBlob(version: UInt8, key: Data, peer: String, name: String, host: String?) -> Data {
        var out: [UInt8] = [0x54, 0x44, 0x4E, 0x43, version] // "CNDT" little-endian
        out += le16(key.count) + Array(key)
        out += le16(peer.utf8.count) + Array(peer.utf8)
        out += le16(name.utf8.count) + Array(name.utf8)
        if version == 2 {
            let h = host ?? ""
            out += le16(h.utf8.count) + Array(h.utf8)
        }
        return Data(out)
    }

    @Test func roundTripWritesNoHost() throws {
        let blob = try PairingSecretPayload.encode(sessionKey: Self.key, peerId: "peer-a", deviceName: "Phone")
        #expect(blob[4] == PairingSecretPayload.versionV2)
        let d = try PairingSecretPayload.decode(blob)
        #expect(d.sessionKey == Self.key)
        #expect(d.peerId == "peer-a")
        #expect(d.deviceName == "Phone")
        #expect(d.legacyLanHost == nil)
        // Byte-identical to what an older build writes with an empty host, so it can still read it.
        #expect(blob == Self.legacyBlob(version: 2, key: Self.key, peer: "peer-a", name: "Phone", host: nil))
    }

    @Test func decodesOlderV2PayloadWithHost() throws {
        let blob = Self.legacyBlob(version: 2, key: Self.key, peer: "peer-a", name: "", host: " 192.168.1.20 ")
        let d = try PairingSecretPayload.decode(blob)
        #expect(d.legacyLanHost == "192.168.1.20")
        #expect(d.deviceName == nil)
    }

    @Test func decodesV1Payload() throws {
        let blob = Self.legacyBlob(version: 1, key: Self.key, peer: "legacy-usb", name: "Pixel", host: nil)
        let d = try PairingSecretPayload.decode(blob)
        #expect(d.peerId == "legacy-usb")
        #expect(d.deviceName == "Pixel")
        #expect(d.legacyLanHost == nil)
    }

    @Test func rejectsBadPayloads() {
        let good = Self.legacyBlob(version: 2, key: Self.key, peer: "p", name: "", host: nil)
        #expect(throws: PairingSecretPayload.CodecError.corrupted) { try PairingSecretPayload.decode(good + Data([0])) }
        #expect(throws: PairingSecretPayload.CodecError.corrupted) { try PairingSecretPayload.decode(good.dropLast()) }
        var badVersion = good
        badVersion[4] = 9
        #expect(throws: PairingSecretPayload.CodecError.corrupted) { try PairingSecretPayload.decode(badVersion) }
        let shortKey = Self.legacyBlob(version: 2, key: Data(count: 8), peer: "p", name: "", host: nil)
        #expect(throws: PairingSecretPayload.CodecError.tooShort) { try PairingSecretPayload.decode(shortKey) }
        let emptyPeer = Self.legacyBlob(version: 2, key: Self.key, peer: "", name: "", host: nil)
        #expect(throws: PairingSecretPayload.CodecError.corrupted) { try PairingSecretPayload.decode(emptyPeer) }
        #expect(throws: PairingSecretPayload.CodecError.tooShort) {
            try PairingSecretPayload.encode(sessionKey: Data(count: 4), peerId: "p", deviceName: nil)
        }
        #expect(throws: PairingSecretPayload.CodecError.corrupted) {
            try PairingSecretPayload.encode(sessionKey: Self.key, peerId: "", deviceName: nil)
        }
    }
}

@Suite struct LastLanHostStoreTests {
    private func withSuite(_ body: (LastLanHostStore, UserDefaults) -> Void) {
        let name = "conduit.tests.lanhost.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: name) else {
            Issue.record("no suite")
            return
        }
        defer { defaults.removePersistentDomain(forName: name) }
        body(LastLanHostStore(defaults: defaults), defaults)
    }

    @Test func migratesLegacyHostOnceAndNeverAgainAfterClear() {
        withSuite { store, _ in
            #expect(store.adopt(peerId: "a", legacyHost: "10.0.0.5") == "10.0.0.5")
            #expect(store.host(forPeer: "a") == "10.0.0.5")
            // The route later cleared it; the Keychain payload still carries the old host.
            let cleared = store.update(host: nil, expectedPeerId: "a")
            #expect(cleared)
            #expect(store.adopt(peerId: "a", legacyHost: "10.0.0.5") == nil)
        }
    }

    @Test func existingValueWinsOverPayload() {
        withSuite { store, _ in
            store.record(peerId: "a", host: "10.0.0.9")
            #expect(store.adopt(peerId: "a", legacyHost: "10.0.0.5") == "10.0.0.9")
        }
    }

    @Test func newPeerReplacesRecord() {
        withSuite { store, _ in
            store.record(peerId: "a", host: "10.0.0.9")
            #expect(store.adopt(peerId: "b", legacyHost: nil) == nil)
            #expect(store.recordedPeerId == "b")
            #expect(store.host(forPeer: "a") == nil)
        }
    }

    @Test func routeUpdateNeedsMatchingPairedPeer() {
        withSuite { store, _ in
            // Not paired: a route-up never creates a record.
            #expect(!store.update(host: "10.0.0.1", expectedPeerId: nil))
            #expect(store.recordedPeerId == nil)
            store.record(peerId: "a", host: nil)
            #expect(store.update(host: " 10.0.0.2 ", expectedPeerId: "a"))
            #expect(store.host(forPeer: "a") == "10.0.0.2")
            #expect(!store.update(host: "10.0.0.2", expectedPeerId: "a"))
            // A stale writer for an older pairing loses.
            #expect(!store.update(host: "10.0.0.3", expectedPeerId: "old"))
            #expect(store.host(forPeer: "a") == "10.0.0.2")
            #expect(store.update(host: "10.0.0.4", expectedPeerId: nil))
        }
    }

    @Test func clearOnUnpairBlocksLateRouteWrites() {
        withSuite { store, defaults in
            store.record(peerId: "a", host: "10.0.0.2")
            store.clear()
            #expect(defaults.string(forKey: LastLanHostStore.hostKey) == nil)
            #expect(defaults.string(forKey: LastLanHostStore.peerKey) == nil)
            #expect(!store.update(host: "10.0.0.2", expectedPeerId: "a"))
            #expect(store.host(forPeer: "a") == nil)
        }
    }

    @Test func normalizes() {
        #expect(LastLanHostStore.normalize("  ") == nil)
        #expect(LastLanHostStore.normalize(nil) == nil)
        #expect(LastLanHostStore.normalize(" h ") == "h")
    }
}
