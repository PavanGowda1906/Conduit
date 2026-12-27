import Foundation

/// The Keychain as `PhoneVault` needs it: one secret per account name.
public protocol SecretItems {
    func read(_ account: String) throws -> Data?
    /// The note next to the secret, without reading the secret: nil when there is no such item,
    /// empty when it was written without one.
    func tag(_ account: String) throws -> String?
    /// Replaces the item (delete, then add: F-22).
    func write(_ account: String, _ data: Data, tag: String) throws
    func remove(_ account: String) throws
}

/// The keys of every paired phone, in one Keychain item.
///
/// One item, because macOS asks the user once per item after every update of an app that is not
/// signed by an Apple team. It is written to one of two names in turn: the new one is written and
/// read back before the old one goes, so a failed write loses nothing.
///
/// The item older builds and the probes know (`paired-device`) stays, as a copy of the phone in
/// use, so going back to an older build keeps working. This class only writes it. Its tag tells
/// when an older build has changed it; then, and only then, the copy is read and wins.
public struct PhoneVault {
    public enum VaultError: Error, Equatable {
        /// The Keychain accepted an item but does not hand the same bytes back.
        case notStored
        case unknownPhone
    }

    public static let copyAccount = "paired-device"
    public static let slots = ["phones-a", "phones-b"]
    /// One item per phone, for a few hours on 2026-12-25. Taken over when the phone is used.
    static func soloAccount(_ peerId: String) -> String { "phone:" + peerId }

    private let items: SecretItems
    private let writer: String
    private let onKeys: (([String: Data]) -> Void)?

    /// `writer` names this build of the app. The first read after an update rewrites the item, so
    /// that it belongs to this build and macOS does not ask again. `onKeys` gets every phone's
    /// `PairingSecretPayload` bytes by peer id whenever the item was read or written anyway, so that nothing
    /// ever reads it a second time for them. It must not keep them.
    public init(items: SecretItems, writer: String = "", onKeys: (([String: Data]) -> Void)? = nil) {
        self.items = items
        self.writer = writer
        self.onKeys = onKeys
    }

    /// The phone in use, nil when none is paired. `expected`: who it is according to the phone
    /// list, for when an interrupted switch lost the copy.
    public func current(expected: String?) throws -> PairingSecretPayload.Decoded? {
        var ring: KeyRing
        do {
            guard let stored = try load() else {
                if let phone = try adoptCopy(into: nil) { return phone }
                return try expected.flatMap { try items.tag(Self.soloAccount($0)) == nil ? nil : try use($0) }
            }
            ring = stored
        } catch {
            // Refused or unreadable: the copy still connects, and nothing is overwritten.
            guard var data = try items.read(Self.copyAccount) else { throw error }
            defer { Self.wipe(&data) }
            return try PairingSecretPayload.decode(data)
        }
        defer { ring.wipe() }
        let tag = try items.tag(Self.copyAccount)
        if let tag, Self.isForeign(tag, ring) { return try adoptCopy(into: ring) }
        let id = expected.flatMap { ring.phones[$0] == nil ? nil : $0 } ?? ring.inUse
        guard let payload = ring.phones[id] else { return nil }
        // Not being able to store now is no reason not to connect: the next launch tries again.
        if tag == nil || id != ring.inUse {
            try? putInUse(id, &ring)
        } else if ring.writer != writer {
            try? store(&ring)
        }
        return try PairingSecretPayload.decode(payload)
    }

    /// Stores a pairing (`payload`: `PairingSecretPayload.encode`). The other phones keep theirs.
    public func save(_ payload: Data, peerId: String, inUse: Bool) throws {
        var ring = try settled()
        defer { ring.wipe() }
        ring.phones[peerId] = payload
        if inUse { try putInUse(peerId, &ring) } else { try store(&ring) }
        try? items.remove(Self.soloAccount(peerId))
    }

    /// Makes a stored phone the one in use. Throws without changing anything when it has no key.
    public func use(_ peerId: String) throws -> PairingSecretPayload.Decoded {
        var ring = try settled()
        defer { ring.wipe() }
        // That item stays until the phone is unpaired or paired again: the build that wrote it needs it.
        if ring.phones[peerId] == nil { ring.phones[peerId] = try items.read(Self.soloAccount(peerId)) }
        guard let payload = ring.phones[peerId] else { throw VaultError.unknownPhone }
        let phone = try PairingSecretPayload.decode(payload)
        guard phone.peerId == peerId else { throw VaultError.unknownPhone }
        try putInUse(peerId, &ring)
        return phone
    }

    /// Unpairs one phone.
    public func remove(_ peerId: String) throws {
        var ring = try settled()
        defer { ring.wipe() }
        try items.remove(Self.soloAccount(peerId))
        if ring.inUse == peerId {
            try items.remove(Self.copyAccount)
            ring.inUse = ""
            ring.tag = ""
        }
        guard ring.phones.removeValue(forKey: peerId) != nil else { return }
        if ring.phones.isEmpty {
            onKeys?([:])
            for slot in Self.slots { try items.remove(slot) }
        } else {
            try store(&ring)
        }
    }

    // MARK: Steps

    /// The ring with the copy's phone in it, stored: from here on the copy may be overwritten.
    private func settled() throws -> KeyRing {
        let ring = try load()
        guard let tag = try items.tag(Self.copyAccount), Self.isForeign(tag, ring) else { return ring ?? KeyRing() }
        guard var data = try items.read(Self.copyAccount) else { return ring ?? KeyRing() }
        defer { Self.wipe(&data) }
        // An unreadable copy protects nothing.
        guard var phone = try? PairingSecretPayload.decode(data) else { return ring ?? KeyRing() }
        phone.wipe()
        var next = ring ?? KeyRing()
        next.phones[phone.peerId] = Data(data)
        next.inUse = phone.peerId
        try store(&next)
        return next
    }

    /// An older build wrote the copy: its phone is the one in use, with that key.
    private func adoptCopy(into ring: KeyRing?) throws -> PairingSecretPayload.Decoded? {
        guard var data = try items.read(Self.copyAccount) else { return nil }
        defer { Self.wipe(&data) }
        let phone = try PairingSecretPayload.decode(data)
        var next = ring ?? KeyRing()
        defer { next.wipe() }
        next.phones[phone.peerId] = Data(data)
        next.inUse = phone.peerId
        // Safe in the ring first; only then may the copy be replaced by one with a tag.
        do {
            try store(&next)
            try putInUse(phone.peerId, &next)
        } catch {
            // It connects anyway, and the next launch tries again.
        }
        return phone
    }

    /// Whether an older build wrote the copy. They write no tag, so an empty one never matches.
    private static func isForeign(_ tag: String, _ ring: KeyRing?) -> Bool { tag.isEmpty || tag != ring?.tag }

    /// The copy first, then the ring: stopped in between, the copy's new tag makes it win. The
    /// phone that was in the copy before is in the ring already (`settled`).
    private func putInUse(_ peerId: String, _ ring: inout KeyRing) throws {
        guard let payload = ring.phones[peerId] else { throw VaultError.unknownPhone }
        let tag = UUID().uuidString
        try writeChecked(Self.copyAccount, payload, tag: tag)
        ring.inUse = peerId
        ring.tag = tag
        try store(&ring)
    }

    private func load() throws -> KeyRing? {
        var newest: KeyRing?
        for (n, slot) in Self.slots.enumerated() where try items.tag(slot) != nil {
            guard var data = try items.read(slot) else { continue }
            defer { Self.wipe(&data) }
            var ring = try KeyRing(data)
            ring.slot = n
            if newest.map({ $0.number < ring.number }) ?? true { newest = ring }
        }
        if let newest { onKeys?(newest.phones) }
        return newest
    }

    private func store(_ ring: inout KeyRing) throws {
        var next = ring
        next.slot = 1 - ring.slot
        next.number += 1
        next.writer = writer
        var data = next.encoded()
        defer { Self.wipe(&data) }
        try writeChecked(Self.slots[next.slot], data, tag: "")
        ring = next
        onKeys?(next.phones)
        try items.remove(Self.slots[1 - next.slot])
    }

    private func writeChecked(_ account: String, _ data: Data, tag: String) throws {
        try items.write(account, data, tag: tag)
        guard var back = try items.read(account) else { throw VaultError.notStored }
        defer { Self.wipe(&back) }
        guard back == data else { throw VaultError.notStored }
    }

    static func wipe(_ data: inout Data) {
        guard !data.isEmpty else { return }
        data.resetBytes(in: 0..<data.count)
    }
}

/// What the one Keychain item holds.
struct KeyRing: Equatable {
    /// Counts the writes: when both names exist after an interrupted write, the higher one counts.
    var number: UInt32 = 0
    /// The tag of the copy this ring belongs to.
    var tag = ""
    var inUse = ""
    var writer = ""
    /// `PairingSecretPayload` bytes by peer id.
    var phones: [String: Data] = [:]
    /// Which name it was read from; not stored.
    var slot = 1

    private static let magic: UInt32 = 0x434E_4452 // "CNDR"

    init() {}

    init(_ data: Data) throws {
        var bytes = data[...]
        func take(_ n: Int) throws -> Data {
            guard bytes.count >= n else { throw PairingSecretPayload.CodecError.corrupted }
            defer { bytes = bytes.dropFirst(n) }
            return Data(bytes.prefix(n))
        }
        func number() throws -> UInt32 { try take(4).reduce(0) { $0 << 8 | UInt32($1) } }
        func text() throws -> String {
            guard let s = String(data: try take(Int(number())), encoding: .utf8) else {
                throw PairingSecretPayload.CodecError.corrupted
            }
            return s
        }
        guard try number() == Self.magic else { throw PairingSecretPayload.CodecError.corrupted }
        self.number = try number()
        tag = try text()
        inUse = try text()
        writer = try text()
        for _ in 0..<(try number()) {
            let id = try text()
            phones[id] = try take(Int(number()))
        }
        guard bytes.isEmpty else { throw PairingSecretPayload.CodecError.corrupted }
    }

    func encoded() -> Data {
        var out = Data()
        out.reserveCapacity(256 + phones.reduce(0) { $0 + $1.value.count + $1.key.utf8.count + 8 })
        func add(_ n: UInt32) { for shift in [24, 16, 8, 0] { out.append(UInt8(truncatingIfNeeded: n >> UInt32(shift))) } }
        func add(_ s: String) { add(UInt32(s.utf8.count)); out.append(contentsOf: s.utf8) }
        add(Self.magic)
        add(number)
        add(tag)
        add(inUse)
        add(writer)
        add(UInt32(phones.count))
        for (id, payload) in phones.sorted(by: { $0.key < $1.key }) {
            add(id)
            add(UInt32(payload.count))
            out.append(payload)
        }
        return out
    }

    mutating func wipe() {
        for id in phones.keys { PhoneVault.wipe(&phones[id]!) }
    }
}
