import ConduitHelpers
import Foundation
import os
import Security

/// Persists the paired `(sessionKey, peerId, deviceName)` credentials of every phone in the macOS
/// Keychain (`kSecClassGenericPassword`, laid out by `PhoneVault`) and the list of phones, without
/// secrets, in UserDefaults (`PhoneRoster`). Everything that says "the pairing" means the phone in
/// use. The items live in the login (file-based) keychain, which ignores
/// `kSecAttrAccessible` (F-59): the item is protected by the keychain's lock and its access list,
/// not by a data-protection class. The attribute is still set so a later move to the
/// data-protection keychain keeps the intended class.
/// Cleanly migrates any legacy plaintext `session.key` file on first load and supports `unpair()`.
/// The phone's last LAN host is kept in UserDefaults (`LastLanHostStore`), not in the payload.
enum SessionSecretStore {
    struct Credentials: Sendable {
        let sessionKey: Data
        let peerId: String
        let deviceName: String?
        let lastLanHost: String?
    }

    /// The Keychain part of a pairing, cached in memory after the first read (Task 13).
    struct Paired: Sendable {
        var sessionKey: Data
        let peerId: String
        let deviceName: String?
    }

    /// One Keychain read per launch: every later load (connect, metadata refresh, discovery) is
    /// served from memory. Replaced on save, wiped with `resetBytes` on unpair.
    private static let cache = SessionKeyCache<Paired>(wipe: { paired in
        paired.sessionKey.resetBytes(in: 0..<paired.sessionKey.count)
    })

    /// The session key when it is already in memory; never touches the Keychain (safe on main).
    static var cachedSessionKey: Data? { cache.cached?.sessionKey }

    enum StoreError: Error, LocalizedError {
        case missing(URL)
        case insecurePermissions(URL)
        case tooShort
        case corrupted
        case keychain(OSStatus)

        var errorDescription: String? {
            switch self {
            case .missing:
                return "No paired device found. Pair your phone first."
            case .insecurePermissions(let url):
                return "Legacy session key \(url.path) must be mode 0600"
            case .tooShort:
                return "Session key must be at least 16 bytes"
            case .corrupted:
                return "Stored session key in Keychain is corrupted"
            case .keychain(let status):
                let detail = (SecCopyErrorMessageString(status, nil) as String?) ?? "OSStatus \(status)"
                return "Keychain error: \(detail)"
            }
        }
    }

    /// A copy of the app under another bundle identifier has its own pairing, as it has its own settings.
    private static let defaultService = (Bundle.main.bundleIdentifier ?? "com.conduit.mac") + ".session"
    private static let legacyPeerId = "legacy-usb"
    private static let minKeyLen = PairingSecretPayload.minKeyLength

    /// The phone's last LAN host lives in UserDefaults, outside the secret payload (audit F-02).
    static let lanHosts = LastLanHostStore(defaults: .standard)

    /// Serialises every read-modify-write of the Keychain item and the LAN-host record (save,
    /// unpair, legacy migration), so a writer can never resurrect a deleted or replaced pairing.
    /// Recursive because `loadCredentials` saves on the legacy-file path.
    private static let lock = NSRecursiveLock()

    private static func locked<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    // MARK: Phones

    /// The list has a lock of its own, never held during Keychain work (which can wait for a
    /// prompt) or while saving, so the main actor may read it at any time.
    private static let phoneList = PhoneRosterStore(load: { PhoneRoster.load(from: .standard) },
                                                    save: { $0.save(to: .standard) })

    /// Every paired phone, without keys.
    static var roster: PhoneRoster { phoneList.roster }

    /// `body` must not call back into this store.
    @discardableResult
    static func updateRoster<T>(_ body: (inout PhoneRoster) -> T) -> T { phoneList.update(body) }

    /// Makes a stored phone the one in use. Throws, with nothing changed, when it has no key.
    static func activate(_ peerId: String) throws -> PairedPhone {
        try locked {
            guard let phone = roster.phone(peerId) else { throw StoreError.missing(fileURL) }
            let d: PairingSecretPayload.Decoded
            do { d = try vault().use(peerId) } catch { throw mapped(error) }
            let leftPeer = lanHosts.recordedPeerId
            let leftHost = leftPeer.flatMap { lanHosts.host(forPeer: $0) }
            updateRoster { r in
                if let leftPeer, leftPeer != peerId { r.setLanHost(leftHost, for: leftPeer) }
                r.activate(peerId)
            }
            lanHosts.record(peerId: peerId, host: phone.lastLanHost)
            cache.store(Paired(sessionKey: d.sessionKey, peerId: d.peerId, deviceName: d.deviceName))
            return phone
        }
    }

    /// A phone that was paired again and has another id now.
    struct Move: Sendable {
        let old: String
        let new: String
    }

    private static let moves = OSAllocatedUnfairLock<[Move]>(initialState: [])

    /// Those since the last call: what is kept for each phone goes with it.
    static func takeMoves() -> [Move] {
        moves.withLock { all in
            defer { all = [] }
            return all
        }
    }

    /// The user says `new` is the phone listed as `old`: one entry, and the old key goes.
    static func merge(old: String, into new: String) throws {
        try locked {
            guard updateRoster({ $0.merge(old: old, into: new) }) else { return }
            moves.withLock { $0.append(Move(old: old, new: new)) }
            try vault().remove(old)
        }
    }

    static var fileURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("session.key")
    }

    /// Records the phone's LAN address after a Wi-Fi route came up. Touches only UserDefaults,
    /// never the Keychain, and only while `expectedPeerId` (when given) is still the paired peer.
    /// The phone list gets it as well: whatever phone comes into use next must know where this one is.
    static func updateLastLanHost(_ host: String?, expectedPeerId: String?) {
        locked {
            lanHosts.update(host: host, expectedPeerId: expectedPeerId)
            guard let peerId = lanHosts.recordedPeerId, (expectedPeerId ?? peerId) == peerId else { return }
            let now = lanHosts.host(forPeer: peerId)
            updateRoster { $0.setLanHost(now, for: peerId) }
        }
    }

    static func load(
        from legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws -> Data {
        try loadCredentials(from: legacyURL, service: service).sessionKey
    }

    static func loadCredentials(
        from legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws -> Credentials {
        guard legacyURL == fileURL, service == defaultService else {
            return try loadCredentialsUncached(from: legacyURL, service: service)
        }
        return try locked {
            let paired = try cache.value {
                do {
                    let c = try loadCredentialsUncached(from: legacyURL, service: service)
                    updateRoster { _ = $0.adopt(peerId: c.peerId, name: c.deviceName, lanHost: c.lastLanHost) }
                    return Paired(sessionKey: c.sessionKey, peerId: c.peerId, deviceName: c.deviceName)
                } catch StoreError.missing {
                    return nil
                }
            }
            guard let paired else { throw StoreError.missing(legacyURL) }
            return Credentials(sessionKey: paired.sessionKey, peerId: paired.peerId, deviceName: paired.deviceName,
                               lastLanHost: lanHosts.host(forPeer: paired.peerId))
        }
    }

    private static func loadCredentialsUncached(
        from legacyURL: URL,
        service: String
    ) throws -> Credentials {
        try locked {
            if let existing = try loadFromKeychain(service: service) {
                if FileManager.default.fileExists(atPath: legacyURL.path) {
                    scrubAndRemove(at: legacyURL)
                }
                // First read for this peer moves a host an older build kept in the payload into
                // UserDefaults; it is never written back to the Keychain.
                let host = lanHosts.adopt(peerId: existing.peerId, legacyHost: existing.legacyLanHost)
                return Credentials(
                    sessionKey: existing.sessionKey,
                    peerId: existing.peerId,
                    deviceName: existing.deviceName,
                    lastLanHost: host
                )
            }

            guard let attrs = try? FileManager.default.attributesOfItem(atPath: legacyURL.path) else {
                throw StoreError.missing(legacyURL)
            }
            let mode = (attrs[.posixPermissions] as? NSNumber)?.intValue ?? 0
            guard mode & 0o077 == 0 else { throw StoreError.insecurePermissions(legacyURL) }
            let data = try Data(contentsOf: legacyURL)
            guard data.count >= minKeyLen else { throw StoreError.tooShort }

            try save(sessionKey: data, peerId: legacyPeerId, deviceName: nil, lastLanHost: nil, legacyURL: legacyURL, service: service)
            scrubAndRemove(at: legacyURL)
            return Credentials(sessionKey: data, peerId: legacyPeerId, deviceName: nil, lastLanHost: nil)
        }
    }

    /// Stores a pairing. The other phones keep theirs; an entry with the same USB serial is the
    /// same phone and is replaced. `inUse: false` adds the phone next to the one in use. Returns
    /// whether it is the phone in use now. `lastLanHost` goes to UserDefaults, bound to `peerId`.
    @discardableResult
    static func save(
        sessionKey: Data,
        peerId: String,
        deviceName: String? = nil,
        lastLanHost: String? = nil,
        usbSerial: String? = nil,
        inUse: Bool = true,
        legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws -> Bool {
        try locked {
            guard sessionKey.count >= minKeyLen else { throw StoreError.tooShort }
            guard !peerId.isEmpty else { throw StoreError.corrupted }
            let isDefault = legacyURL == fileURL && service == defaultService
            // A phone an older build paired is only in the Keychain until it was read once.
            if isDefault, roster.phones.isEmpty, var known = try? loadFromKeychain(service: service) {
                known.wipe()
                updateRoster { _ = $0.adopt(peerId: known.peerId, name: known.deviceName, lanHost: lanHosts.host(forPeer: known.peerId)) }
            }
            var next = isDefault ? roster : PhoneRoster()
            let replaced = next.paired(peerId: peerId, name: deviceName ?? "Phone", usbSerial: usbSerial,
                                       lanHost: lastLanHost, inUse: inUse)
            let nowInUse = next.inUse?.peerId == peerId
            var encoded: Data
            do {
                encoded = try PairingSecretPayload.encode(sessionKey: sessionKey, peerId: peerId, deviceName: deviceName)
            } catch {
                throw mapped(error)
            }
            defer { zeroize(&encoded) }
            let keys = vault(service)
            do { try keys.save(encoded, peerId: peerId, inUse: nowInUse) } catch { throw mapped(error) }
            if FileManager.default.fileExists(atPath: legacyURL.path) { scrubAndRemove(at: legacyURL) }
            guard isDefault else { return nowInUse }
            // Not `next`: what was learned about a phone meanwhile stays.
            updateRoster { _ = $0.paired(peerId: peerId, name: deviceName ?? "Phone", usbSerial: usbSerial,
                                         lanHost: lastLanHost, inUse: inUse) }
            // Its old key opens nothing any more; one that stays behind harms nothing either.
            for old in replaced {
                try? keys.remove(old)
                moves.withLock { $0.append(Move(old: old, new: peerId)) }
            }
            if nowInUse {
                lanHosts.record(peerId: peerId, host: lastLanHost)
                cache.store(Paired(sessionKey: sessionKey, peerId: peerId, deviceName: deviceName))
            }
            return nowInUse
        }
    }

    /// Unpairs one phone and leaves the others. Returns the phone in use afterwards, if any.
    static func unpair(_ peerId: String) throws -> PairedPhone? {
        try locked {
            let wasInUse = roster.inUse?.peerId == peerId
            do { try vault().remove(peerId) } catch { throw mapped(error) }
            if FileManager.default.fileExists(atPath: fileURL.path) { scrubAndRemove(at: fileURL) }
            updateRoster { $0.remove(peerId) }
            guard wasInUse else { return roster.inUse }
            lanHosts.clear()
            // The in-memory key goes with the Keychain item (zeroized, Task 13).
            cache.clear()
            guard let next = roster.inUse else { return nil }
            return try activate(next.peerId)
        }
    }

    // MARK: - Keychain & Encoding Helpers

    private static func loadFromKeychain(service: String) throws -> PairingSecretPayload.Decoded? {
        do {
            return try vault(service)
                .current(expected: service == defaultService ? roster.inUse?.peerId : nil)
        } catch {
            throw mapped(error)
        }
    }

    private static func vault(_ service: String = defaultService) -> PhoneVault {
        PhoneVault(items: KeychainItems(service: service), writer: buildName,
                   onKeys: service == defaultService ? { links.update($0) } : nil)
    }

    /// Recognises what any paired phone announces on the network.
    static let links = PhoneLinks()

    /// Different for every build of the app: when its binary was written.
    private static let buildName: String = {
        guard let path = Bundle.main.executablePath,
              let date = (try? FileManager.default.attributesOfItem(atPath: path))?[.modificationDate] as? Date else { return "" }
        return String(Int(date.timeIntervalSince1970))
    }()

    private static func mapped(_ error: Error) -> StoreError {
        switch error {
        case let e as StoreError: return e
        case let e as KeychainItems.Failure: return .keychain(e.status)
        case PairingSecretPayload.CodecError.tooShort: return .tooShort
        case PhoneVault.VaultError.unknownPhone: return .missing(fileURL)
        case PhoneVault.VaultError.notStored: return .keychain(errSecIO)
        default: return .corrupted
        }
    }

    private static func scrubAndRemove(at url: URL) {
        if let size = (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? NSNumber)?.intValue,
           size > 0 && size <= 65536 {
            if let handle = try? FileHandle(forWritingTo: url) {
                try? handle.seek(toOffset: 0)
                try? handle.write(contentsOf: Data(count: size))
                try? handle.close()
            }
        }
        try? FileManager.default.removeItem(at: url)
    }

    private static func zeroize(_ data: inout Data) {
        guard !data.isEmpty else { return }
        data.resetBytes(in: 0..<data.count)
    }
}
