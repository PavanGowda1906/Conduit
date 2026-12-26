import Foundation
import Testing
@testable import ConduitHelpers

/// A Keychain in memory that can fail after any number of writes and lie about what it stored.
private final class FakeItems: SecretItems {
    struct Broken: Error {}
    var items: [String: Data] = [:]
    var tags: [String: String] = [:]
    var budget = Int.max
    var dropsWrites = false
    private(set) var secretReads: [String] = []

    private func step() throws {
        guard budget > 0 else { throw Broken() }
        budget -= 1
    }

    func read(_ account: String) throws -> Data? {
        if refused.contains(account) { throw Broken() }
        secretReads.append(account)
        return items[account]
    }
    var refused: Set<String> = []
    func tag(_ account: String) throws -> String? { items[account] == nil ? nil : tags[account] ?? "" }
    func write(_ account: String, _ data: Data, tag: String) throws {
        // Like the real one (F-22): delete, then add.
        try step()
        items[account] = nil
        try step()
        if !dropsWrites { items[account] = data; tags[account] = tag }
    }
    func remove(_ account: String) throws { try step(); items[account] = nil }

    /// An older build stores a pairing: only the copy, and without a tag.
    func olderBuildPairs(_ data: Data) { items["paired-device"] = data; tags["paired-device"] = nil }
    var names: [String] { items.keys.map { $0.hasPrefix("phones-") ? "phones" : $0 }.sorted() }
}

@Suite struct PhoneVaultTests {
    private func payload(_ peer: String, _ key: UInt8) throws -> Data {
        try PairingSecretPayload.encode(sessionKey: Data(repeating: key, count: 32), peerId: peer, deviceName: peer)
    }
    private func key(_ d: PairingSecretPayload.Decoded?) -> UInt8? { d?.sessionKey.first }

    @Test func anOlderBuildsPairingIsTakenOverAndStays() throws {
        let k = FakeItems()
        k.olderBuildPairs(try payload("vivo", 1))
        let v = PhoneVault(items: k)
        #expect(try key(v.current(expected: nil)) == 1)
        #expect(k.names == ["paired-device", "phones"])
        let before = k.secretReads.count
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(k.secretReads.count == before + 1, "later launches read one secret, like before")
    }

    /// The other phones' keys come along with the one read for the phone in use: never a read of their own.
    @Test func everyKeyIsHandedOverWithoutAnotherRead() throws {
        let k = FakeItems()
        var seen: [[String]] = []
        let v = PhoneVault(items: k, onKeys: { seen.append($0.keys.sorted()) })
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        #expect(seen.last == ["poco", "vivo"])
        seen = []
        let before = k.secretReads.count
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(k.secretReads.count == before + 1)
        #expect(seen == [["poco", "vivo"]])
        try v.remove("poco")
        #expect(seen.last == ["vivo"])
        try v.remove("vivo")
        #expect(seen.last == [])
    }

    /// macOS asks once per item a new build reads, and never for one that build wrote itself.
    @Test func anUpdateReadsOneForeignSecretHoweverManyPhones() throws {
        let k = FakeItems()
        let old = PhoneVault(items: k, writer: "1")
        for (n, p) in ["vivo", "poco", "j6"].enumerated() { try old.save(try payload(p, UInt8(n + 1)), peerId: p, inUse: n == 0) }
        let foreign = k.items
        let new = PhoneVault(items: k, writer: "2")
        let start = k.secretReads.count
        #expect(try key(new.current(expected: "vivo")) == 1)
        #expect(try key(new.use("poco")) == 2)
        #expect(try key(new.use("j6")) == 3)
        #expect(try key(new.use("vivo")) == 1)
        // A read counts as foreign while the item still holds what the old build wrote there.
        let asked = k.secretReads[start...].prefix { $0 != "phones-a" && $0 != "phones-b" || foreign[$0] != nil }
        #expect(asked.count == 1, "asked: \(Array(k.secretReads[start...]))")
        #expect(k.names == ["paired-device", "phones"])
    }

    /// The layout of a few hours on 2026-12-25: one item per phone.
    @Test func keysInItemsOfTheirOwnAreTakenOver() throws {
        let k = FakeItems()
        k.olderBuildPairs(try payload("vivo", 1))
        k.items["phone:vivo"] = try payload("vivo", 1)
        k.items["phone:poco"] = try payload("poco", 2)
        let v = PhoneVault(items: k)
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(try key(v.use("poco")) == 2)
        #expect(k.items["phone:poco"] != nil, "the build that wrote it still finds it")
        #expect(try key(v.use("vivo")) == 1)
        try v.remove("vivo")
        #expect(k.names == ["phone:poco", "phones"], "unpaired means gone everywhere")
        #expect(try key(v.use("poco")) == 2)
    }

    /// The user says no to macOS: the copy may still connect, and no key is overwritten.
    @Test func aRefusedReadOverwritesNothing() throws {
        let k = FakeItems()
        let v = PhoneVault(items: k)
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        let before = k.items
        k.refused = Set(PhoneVault.slots)
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(throws: (any Error).self) { try v.use("poco") }
        #expect(throws: (any Error).self) { try v.save(try payload("j6", 3), peerId: "j6", inUse: true) }
        #expect(k.items == before)
    }

    @Test func switchingKeepsBothKeysAndMovesTheCopyForOlderBuilds() throws {
        let k = FakeItems()
        let v = PhoneVault(items: k)
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        #expect(try key(v.current(expected: "vivo")) == 1, "adding a phone does not switch")
        #expect(try key(v.use("poco")) == 2)
        #expect(try key(v.current(expected: "poco")) == 2)
        #expect(try PairingSecretPayload.decode(#require(k.items["paired-device"])).peerId == "poco")
        #expect(try key(v.use("vivo")) == 1)
        #expect(throws: PhoneVault.VaultError.self) { try v.use("nobody") }
        #expect(try key(v.current(expected: "vivo")) == 1, "a failed switch changes nothing")
    }

    @Test func unpairingRemovesOnlyThatPhone() throws {
        let k = FakeItems()
        let v = PhoneVault(items: k)
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        try v.remove("poco")
        #expect(k.names == ["paired-device", "phones"])
        #expect(throws: PhoneVault.VaultError.self) { try v.use("poco") }
        try v.remove("vivo")
        #expect(k.items.isEmpty)
        #expect(try v.current(expected: nil) == nil)
    }

    /// Stopped after every possible number of steps, no key is ever lost and the next run finishes.
    @Test func interruptedAnywhereNothingIsLost() throws {
        var interrupted = 0
        for budget in 0..<24 {
            let k = FakeItems()
            k.olderBuildPairs(try payload("vivo", 1))
            let v = PhoneVault(items: k)
            k.budget = budget
            do {
                _ = try v.current(expected: nil)
                try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
                _ = try v.use("poco")
            } catch { interrupted += 1 }
            k.budget = .max
            #expect(try key(v.use("vivo")) == 1, "budget \(budget)")
            #expect(try key(v.current(expected: "vivo")) == 1, "budget \(budget)")
            #expect(k.names == ["paired-device", "phones"], "budget \(budget)")
        }
        #expect(interrupted > 8)
    }

    /// A new key for a phone, stopped after any number of steps: the phone keeps the old or the new
    /// one. A save that reported failure may still count at the next launch; the phone has the new
    /// key by then, so that is the one that works.
    @Test func aFailedSaveOfTheSamePhoneLeavesOneOfItsKeys() throws {
        var failed = 0
        for budget in 0..<10 {
            let k = FakeItems()
            let v = PhoneVault(items: k)
            try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
            try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
            k.budget = budget
            let saved = (try? v.save(try payload("vivo", 9), peerId: "vivo", inUse: true)) != nil
            k.budget = .max
            let left = try key(v.current(expected: "vivo"))
            #expect(left == 9 || (!saved && left == 1), "budget \(budget): \(String(describing: left))")
            #expect(try key(v.use("poco")) == 2, "budget \(budget)")
            #expect(try key(v.use("vivo")) == left, "budget \(budget)")
            if !saved { failed += 1 }
        }
        #expect(failed > 3)
    }

    /// Only the item of its own is left of the phone in use (an interrupted switch in the build that wrote them).
    @Test func aPhoneWithOnlyAnItemOfItsOwnStillLoads() throws {
        let k = FakeItems()
        k.items["phone:vivo"] = try payload("vivo", 1)
        let v = PhoneVault(items: k)
        #expect(try v.current(expected: nil) == nil)
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(k.items["paired-device"] != nil)
        #expect(try key(v.current(expected: "vivo")) == 1)
    }

    @Test func aStoreThatKeepsNothingIsNoticed() throws {
        let k = FakeItems()
        k.olderBuildPairs(try payload("vivo", 1))
        k.dropsWrites = true
        let v = PhoneVault(items: k)
        // The pairing still loads; it just is not taken over yet.
        #expect(try key(v.current(expected: nil)) == 1)
        #expect(k.names == ["paired-device"])
        #expect(throws: PhoneVault.VaultError.self) { try v.save(try payload("poco", 2), peerId: "poco", inUse: false) }
    }

    /// The copy went missing (an interrupted switch): the phone in use still loads, and it is put back.
    @Test func aMissingCopyIsRestored() throws {
        let k = FakeItems()
        let v = PhoneVault(items: k)
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        k.items["paired-device"] = nil
        #expect(try key(v.current(expected: "vivo")) == 1)
        #expect(k.items["paired-device"] != nil)
    }

    /// Back in an older build the phone was paired again: that build only knows the copy.
    @Test func theCopyWinsWhenAnOlderBuildChangedTheKey() throws {
        let k = FakeItems()
        let v = PhoneVault(items: k)
        try v.save(try payload("vivo", 1), peerId: "vivo", inUse: true)
        try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
        k.olderBuildPairs(try payload("vivo", 7))
        _ = try v.use("poco")
        #expect(try key(v.use("vivo")) == 7)
    }

    /// The same, when this build only ever took the pairing over and wrote none itself.
    @Test func anOlderBuildsNewKeyIsNoticedAfterATakeOver() throws {
        for addsAnother in [false, true] {
            let k = FakeItems()
            k.olderBuildPairs(try payload("vivo", 1))
            let v = PhoneVault(items: k)
            if addsAnother {
                try v.save(try payload("poco", 2), peerId: "poco", inUse: false)
            } else {
                #expect(try key(v.current(expected: nil)) == 1)
            }
            k.olderBuildPairs(try payload("vivo", 7))
            #expect(try key(v.current(expected: "vivo")) == 7, "adds another: \(addsAnother)")
            #expect(try key(v.use("vivo")) == 7)
        }
    }

    @Test func anItemThatCannotBeReadIsLeftAlone() throws {
        let k = FakeItems()
        k.items["paired-device"] = Data("junk".utf8)
        let v = PhoneVault(items: k)
        #expect(throws: PairingSecretPayload.CodecError.self) { try v.current(expected: nil) }
        #expect(k.items["paired-device"] == Data("junk".utf8))
    }
}
