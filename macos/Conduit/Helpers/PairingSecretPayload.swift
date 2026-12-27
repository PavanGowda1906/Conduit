import Foundation

/// Binary codec for the Keychain pairing payload (`"CNDT"` magic, version, length-prefixed
/// session key, peer id, device name and, in v2, a last-LAN-host field).
///
/// The last LAN host no longer lives in the Keychain (audit F-02): route changes would otherwise
/// rewrite the item that holds the session key. `encode` still writes v2, with an empty host, so
/// older builds that read the same item keep working. `decode` still returns a host that an older
/// build stored, so it can be moved to `LastLanHostStore` once.
public enum PairingSecretPayload {
    public static let magic: UInt32 = 0x434E4454 // "CNDT"
    public static let versionV1: UInt8 = 1
    public static let versionV2: UInt8 = 2
    public static let minKeyLength = 16

    public enum CodecError: Error, Equatable {
        case corrupted
        case tooShort
    }

    public struct Decoded: Sendable {
        public private(set) var sessionKey: Data
        public let peerId: String
        public let deviceName: String?
        /// Host an older build kept in the payload; nil for v1 and for every payload written now.
        public let legacyLanHost: String?

        /// Overwrites the key; for a pairing that was only read to see whose it is.
        public mutating func wipe() {
            sessionKey.resetBytes(in: 0..<sessionKey.count)
        }
    }

    /// Encodes v2 with an empty host field. The caller zeroes the returned buffer after use.
    public static func encode(sessionKey: Data, peerId: String, deviceName: String?) throws -> Data {
        guard sessionKey.count >= minKeyLength else { throw CodecError.tooShort }
        let peerBytes = Data(peerId.utf8)
        let nameBytes = Data((deviceName ?? "").utf8)
        guard !peerBytes.isEmpty,
              sessionKey.count <= Int(UInt16.max),
              peerBytes.count <= Int(UInt16.max),
              nameBytes.count <= Int(UInt16.max)
        else {
            throw CodecError.corrupted
        }
        var out = Data()
        out.reserveCapacity(4 + 1 + 8 + sessionKey.count + peerBytes.count + nameBytes.count)
        appendLE(magic, to: &out)
        out.append(versionV2)
        appendLE(UInt16(sessionKey.count), to: &out)
        out.append(sessionKey)
        appendLE(UInt16(peerBytes.count), to: &out)
        out.append(peerBytes)
        appendLE(UInt16(nameBytes.count), to: &out)
        out.append(nameBytes)
        appendLE(UInt16(0), to: &out)
        return out
    }

    public static func decode(_ data: Data) throws -> Decoded {
        var offset = 0
        guard try readUInt32LE(data, offset: &offset) == magic else { throw CodecError.corrupted }
        let version = try readUInt8(data, offset: &offset)
        guard version == versionV1 || version == versionV2 else { throw CodecError.corrupted }
        let keyLen = Int(try readUInt16LE(data, offset: &offset))
        guard keyLen >= minKeyLength else { throw CodecError.tooShort }
        let key = try readBytes(data, count: keyLen, offset: &offset)
        let peerLen = Int(try readUInt16LE(data, offset: &offset))
        let peerData = try readBytes(data, count: peerLen, offset: &offset)
        let nameLen = Int(try readUInt16LE(data, offset: &offset))
        let nameData = try readBytes(data, count: nameLen, offset: &offset)
        var hostData = Data()
        if version == versionV2 {
            let hostLen = Int(try readUInt16LE(data, offset: &offset))
            hostData = try readBytes(data, count: hostLen, offset: &offset)
        }
        guard offset == data.count,
              let peerId = String(data: peerData, encoding: .utf8),
              !peerId.isEmpty,
              let rawName = String(data: nameData, encoding: .utf8),
              let rawHost = String(data: hostData, encoding: .utf8)
        else {
            var scrub = key
            scrub.resetBytes(in: 0..<scrub.count)
            throw CodecError.corrupted
        }
        return Decoded(
            sessionKey: key,
            peerId: peerId,
            deviceName: rawName.isEmpty ? nil : rawName,
            legacyLanHost: LastLanHostStore.normalize(rawHost)
        )
    }

    private static func appendLE(_ value: UInt16, to data: inout Data) {
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
    }

    private static func appendLE(_ value: UInt32, to data: inout Data) {
        var le = value.littleEndian
        withUnsafeBytes(of: &le) { data.append(contentsOf: $0) }
    }

    private static func readUInt8(_ data: Data, offset: inout Int) throws -> UInt8 {
        guard offset + 1 <= data.count else { throw CodecError.corrupted }
        defer { offset += 1 }
        return data[data.startIndex + offset]
    }

    private static func readUInt16LE(_ data: Data, offset: inout Int) throws -> UInt16 {
        guard offset + 2 <= data.count else { throw CodecError.corrupted }
        let b0 = UInt16(data[data.startIndex + offset])
        let b1 = UInt16(data[data.startIndex + offset + 1])
        offset += 2
        return b0 | (b1 << 8)
    }

    private static func readUInt32LE(_ data: Data, offset: inout Int) throws -> UInt32 {
        guard offset + 4 <= data.count else { throw CodecError.corrupted }
        var v: UInt32 = 0
        for i in 0..<4 {
            v |= UInt32(data[data.startIndex + offset + i]) << (8 * i)
        }
        offset += 4
        return v
    }

    private static func readBytes(_ data: Data, count: Int, offset: inout Int) throws -> Data {
        guard count >= 0, offset + count <= data.count else { throw CodecError.corrupted }
        let start = data.startIndex + offset
        offset += count
        return Data(data[start..<(start + count)])
    }
}

/// The phone's last LAN address, kept in UserDefaults (not the Keychain) and bound to the peer id
/// it was learned for (audit F-02). A write for another peer, or after an unpair, is a no-op, so
/// a route-up that races an Unpair or a re-pair can never resurrect or overwrite pairing state.
/// All access is serialised by an internal lock.
public final class LastLanHostStore: @unchecked Sendable {
    public static let hostKey = DefaultsKey.lastLanHost.rawValue
    public static let peerKey = DefaultsKey.lastLanHostPeer.rawValue

    private let defaults: UserDefaults
    private let lock = NSLock()

    public init(defaults: UserDefaults) {
        self.defaults = defaults
    }

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    /// Trimmed host, or nil when empty.
    public static func normalize(_ host: String?) -> String? {
        let clean = host?.trimmingCharacters(in: .whitespacesAndNewlines)
        return (clean?.isEmpty == false) ? clean : nil
    }

    /// The peer the stored record belongs to, if any.
    public var recordedPeerId: String? {
        locked { defaults.string(forKey: Self.peerKey) }
    }

    /// Host for `peerId`, or nil when none is stored for that peer.
    public func host(forPeer peerId: String) -> String? {
        locked {
            guard defaults.string(forKey: Self.peerKey) == peerId else { return nil }
            return defaults.string(forKey: Self.hostKey)
        }
    }

    /// Called on every Keychain read. The first read for a peer adopts the host an older build kept
    /// in the payload; later reads keep whatever UserDefaults holds (including a cleared host), so
    /// the stale payload value is never migrated twice. Returns the host for `peerId`.
    @discardableResult
    public func adopt(peerId: String, legacyHost: String?) -> String? {
        locked {
            if defaults.string(forKey: Self.peerKey) == peerId {
                return defaults.string(forKey: Self.hostKey)
            }
            let host = Self.normalize(legacyHost)
            defaults.set(peerId, forKey: Self.peerKey)
            if let host {
                defaults.set(host, forKey: Self.hostKey)
            } else {
                defaults.removeObject(forKey: Self.hostKey)
            }
            return host
        }
    }

    /// A new pairing: replaces the record outright.
    public func record(peerId: String, host: String?) {
        locked {
            defaults.set(peerId, forKey: Self.peerKey)
            if let host = Self.normalize(host) {
                defaults.set(host, forKey: Self.hostKey)
            } else {
                defaults.removeObject(forKey: Self.hostKey)
            }
        }
    }

    /// A LAN route came up. Writes only while a record exists and, when `expectedPeerId` is given,
    /// only if it is still that peer's. Returns whether the stored value changed.
    @discardableResult
    public func update(host: String?, expectedPeerId: String?) -> Bool {
        locked {
            guard let stored = defaults.string(forKey: Self.peerKey) else { return false }
            if let expectedPeerId, expectedPeerId != stored { return false }
            let host = Self.normalize(host)
            guard defaults.string(forKey: Self.hostKey) != host else { return false }
            if let host {
                defaults.set(host, forKey: Self.hostKey)
            } else {
                defaults.removeObject(forKey: Self.hostKey)
            }
            return true
        }
    }

    /// Unpair: forget the host and the peer it belonged to.
    public func clear() {
        locked {
            defaults.removeObject(forKey: Self.hostKey)
            defaults.removeObject(forKey: Self.peerKey)
        }
    }
}

/// The paired session key, kept in memory after the first Keychain read (HANDOFF Task 13), so a
/// launch reads the Keychain once (off the main actor) and later connects never ask again.
///
/// The loader runs at most once per state change: `store` replaces the value after a pairing or
/// key rotation, `clear` wipes it on unpair (the cached key bytes are overwritten with
/// `resetBytes`, then dropped). An absent pairing is cached as absent until `store`.
public final class SessionKeyCache<Value: Sendable>: @unchecked Sendable {
    private enum State {
        case unknown
        case absent
        case loaded(Value)
    }

    private let lock = NSLock()
    private var state: State = .unknown
    private let wipe: (inout Value) -> Void
    /// Loader calls so far (each is one Keychain read in the app).
    public private(set) var loads = 0

    /// `wipe` overwrites the secret in place (called on `clear` and on replacement).
    public init(wipe: @escaping (inout Value) -> Void) {
        self.wipe = wipe
    }

    /// The cached value, or the loader's answer (nil = not paired), cached either way. A loader
    /// error is not cached: the next call asks again.
    ///
    /// The lock is not held while the loader runs: a Keychain read (or prompt) must never block
    /// `cached` on the main actor, and a loader that saves (legacy migration calls `store`) must
    /// not deadlock. Callers that need one load at a time serialise around this call.
    public func value(load: () throws -> Value?) rethrows -> Value? {
        lock.lock()
        switch state {
        case .loaded(let v):
            lock.unlock()
            return v
        case .absent:
            lock.unlock()
            return nil
        case .unknown:
            lock.unlock()
        }
        let loaded = try load()
        lock.lock()
        defer { lock.unlock() }
        loads += 1
        switch state {
        case .loaded(let v):
            // Stored (a pairing or migration saved) while the loader ran: that value wins.
            return v
        case .absent:
            // Cleared (unpaired) while the loader ran.
            return nil
        case .unknown:
            state = loaded.map { .loaded($0) } ?? .absent
            return loaded
        }
    }

    /// The cached value without loading: nil when unknown or absent.
    public var cached: Value? {
        lock.lock()
        defer { lock.unlock() }
        if case .loaded(let v) = state { return v }
        return nil
    }

    public var isKnown: Bool {
        lock.lock()
        defer { lock.unlock() }
        if case .unknown = state { return false }
        return true
    }

    /// A new pairing or rotated key was saved.
    public func store(_ value: Value) {
        lock.lock()
        defer { lock.unlock() }
        wipeLocked()
        state = .loaded(value)
    }

    /// Unpair: wipes the cached secret and remembers "not paired".
    public func clear() {
        lock.lock()
        defer { lock.unlock() }
        wipeLocked()
        state = .absent
    }

    /// Forget without asserting anything (the next read goes to the store again).
    public func invalidate() {
        lock.lock()
        defer { lock.unlock() }
        wipeLocked()
        state = .unknown
    }

    private func wipeLocked() {
        guard case .loaded(var v) = state else { return }
        // Drop the enum's reference first, so `v` owns the bytes and the wipe is not a copy.
        state = .unknown
        wipe(&v)
    }
}
