import ConduitHelpers
import Foundation
import Security

/// Persists the paired `(sessionKey, peerId, deviceName)` credentials in the macOS Keychain
/// (`kSecClassGenericPassword`, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`).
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

    private static let defaultService = "com.conduit.mac.session"
    private static let account = "paired-device"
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

    static var fileURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("session.key")
    }

    static var isPaired: Bool {
        (try? loadCredentials()) != nil
    }

    static func currentMetadata(
        from legacyURL: URL = fileURL,
        service: String = defaultService
    ) -> (peerId: String, deviceName: String?)? {
        guard let creds = try? loadCredentials(from: legacyURL, service: service) else { return nil }
        return (creds.peerId, creds.deviceName)
    }

    static func currentLastLanHost(
        from legacyURL: URL = fileURL,
        service: String = defaultService
    ) -> String? {
        guard let creds = try? loadCredentials(from: legacyURL, service: service) else { return nil }
        return creds.lastLanHost
    }

    /// Records the phone's LAN address after a Wi-Fi route came up. Touches only UserDefaults,
    /// never the Keychain, and only while `expectedPeerId` (when given) is still the paired peer.
    static func updateLastLanHost(_ host: String?, expectedPeerId: String?) {
        locked { _ = lanHosts.update(host: host, expectedPeerId: expectedPeerId) }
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

    /// Stores a new pairing. `lastLanHost` goes to UserDefaults, bound to `peerId`.
    static func save(
        sessionKey: Data,
        peerId: String,
        deviceName: String? = nil,
        lastLanHost: String? = nil,
        legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws {
        try locked {
            try saveLocked(
                sessionKey: sessionKey,
                peerId: peerId,
                deviceName: deviceName,
                legacyURL: legacyURL,
                service: service
            )
            lanHosts.record(peerId: peerId, host: lastLanHost)
            if legacyURL == fileURL, service == defaultService {
                cache.store(Paired(sessionKey: sessionKey, peerId: peerId, deviceName: deviceName))
            }
        }
    }

    private static func saveLocked(
        sessionKey: Data,
        peerId: String,
        deviceName: String?,
        legacyURL: URL,
        service: String
    ) throws {
        guard sessionKey.count >= minKeyLen else { throw StoreError.tooShort }
        guard !peerId.isEmpty else { throw StoreError.corrupted }

        var encoded: Data
        do {
            encoded = try PairingSecretPayload.encode(sessionKey: sessionKey, peerId: peerId, deviceName: deviceName)
        } catch {
            throw mapped(error)
        }
        defer { zeroize(&encoded) }

        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let updateAttrs: [String: Any] = [
            kSecAttrLabel as String: "Conduit Session Key",
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecValueData as String: encoded,
        ]

        let status = SecItemUpdate(query as CFDictionary, updateAttrs as CFDictionary)
        if status == errSecItemNotFound {
            var addAttrs = query
            for (k, v) in updateAttrs { addAttrs[k] = v }
            let addStatus = SecItemAdd(addAttrs as CFDictionary, nil)
            if addStatus == errSecDuplicateItem {
                SecItemDelete(query as CFDictionary)
                let retry = SecItemAdd(addAttrs as CFDictionary, nil)
                guard retry == errSecSuccess else { throw StoreError.keychain(retry) }
            } else if addStatus != errSecSuccess {
                throw StoreError.keychain(addStatus)
            }
        } else if status != errSecSuccess {
            throw StoreError.keychain(status)
        }

        if FileManager.default.fileExists(atPath: legacyURL.path) {
            scrubAndRemove(at: legacyURL)
        }
    }

    static func unpair(legacyURL: URL = fileURL, service: String = defaultService) throws {
        try locked {
            let query: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: account,
            ]
            let status = SecItemDelete(query as CFDictionary)
            if status != errSecSuccess && status != errSecItemNotFound {
                throw StoreError.keychain(status)
            }
            lanHosts.clear()
            if FileManager.default.fileExists(atPath: legacyURL.path) {
                scrubAndRemove(at: legacyURL)
            }
            // The in-memory key goes with the Keychain item (zeroized, Task 13).
            if legacyURL == fileURL, service == defaultService { cache.clear() }
        }
    }

    // MARK: - Keychain & Encoding Helpers

    private static func loadFromKeychain(service: String) throws -> PairingSecretPayload.Decoded? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecReturnData as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw StoreError.keychain(status) }
        guard var data = result as? Data else { throw StoreError.corrupted }
        defer { zeroize(&data) }
        do {
            return try PairingSecretPayload.decode(data)
        } catch {
            throw mapped(error)
        }
    }

    private static func mapped(_ error: Error) -> StoreError {
        if let codec = error as? PairingSecretPayload.CodecError, codec == .tooShort { return .tooShort }
        return .corrupted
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
