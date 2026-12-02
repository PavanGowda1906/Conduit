import Foundation
import Security

/// Persists the paired `(sessionKey, peerId, deviceName)` credentials in the macOS Keychain
/// (`kSecClassGenericPassword`, `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`).
/// Cleanly migrates any legacy plaintext `session.key` file on first load and supports `unpair()`.
enum SessionSecretStore {
    struct Credentials: Sendable {
        let sessionKey: Data
        let peerId: String
        let deviceName: String?
        let lastLanHost: String?
    }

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
    private static let payloadMagic: UInt32 = 0x434E4454 // "CNDT"
    private static let payloadVersionV1: UInt8 = 1
    private static let payloadVersionV2: UInt8 = 2
    private static let minKeyLen = 16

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

    static func updateLastLanHost(
        _ host: String?,
        legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws {
        let clean = host?.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalized = (clean?.isEmpty == false) ? clean : nil
        let existing = try loadCredentials(from: legacyURL, service: service)
        if existing.lastLanHost == normalized { return }
        try save(
            sessionKey: existing.sessionKey,
            peerId: existing.peerId,
            deviceName: existing.deviceName,
            lastLanHost: normalized,
            legacyURL: legacyURL,
            service: service
        )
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
        if let existing = try loadFromKeychain(service: service) {
            if FileManager.default.fileExists(atPath: legacyURL.path) {
                scrubAndRemove(at: legacyURL)
            }
            return existing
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

    static func save(
        sessionKey: Data,
        peerId: String,
        deviceName: String? = nil,
        lastLanHost: String? = nil,
        legacyURL: URL = fileURL,
        service: String = defaultService
    ) throws {
        guard sessionKey.count >= minKeyLen else { throw StoreError.tooShort }
        guard !peerId.isEmpty else { throw StoreError.corrupted }

        var encoded = try encodePayload(
            sessionKey: sessionKey,
            peerId: peerId,
            deviceName: deviceName,
            lastLanHost: lastLanHost
        )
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
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
        let status = SecItemDelete(query as CFDictionary)
        if status != errSecSuccess && status != errSecItemNotFound {
            throw StoreError.keychain(status)
        }
        if FileManager.default.fileExists(atPath: legacyURL.path) {
            scrubAndRemove(at: legacyURL)
        }
    }

    // MARK: - Keychain & Encoding Helpers

    private static func loadFromKeychain(service: String) throws -> Credentials? {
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
        return try decodePayload(data)
    }

    private static func encodePayload(
        sessionKey: Data,
        peerId: String,
        deviceName: String?,
        lastLanHost: String?
    ) throws -> Data {
        let peerBytes = Data(peerId.utf8)
        let nameBytes = Data((deviceName ?? "").utf8)
        let hostBytes = Data((lastLanHost ?? "").utf8)
        guard sessionKey.count <= Int(UInt16.max),
              peerBytes.count <= Int(UInt16.max),
              nameBytes.count <= Int(UInt16.max),
              hostBytes.count <= Int(UInt16.max)
        else {
            throw StoreError.corrupted
        }
        var out = Data()
        appendLE(payloadMagic, to: &out)
        out.append(payloadVersionV2)
        appendLE(UInt16(sessionKey.count), to: &out)
        out.append(sessionKey)
        appendLE(UInt16(peerBytes.count), to: &out)
        out.append(peerBytes)
        appendLE(UInt16(nameBytes.count), to: &out)
        out.append(nameBytes)
        appendLE(UInt16(hostBytes.count), to: &out)
        out.append(hostBytes)
        return out
    }

    private static func decodePayload(_ data: Data) throws -> Credentials {
        var offset = 0
        let magic = try readUInt32LE(data, offset: &offset)
        guard magic == payloadMagic else { throw StoreError.corrupted }
        let version = try readUInt8(data, offset: &offset)
        guard version == payloadVersionV1 || version == payloadVersionV2 else { throw StoreError.corrupted }
        let keyLen = Int(try readUInt16LE(data, offset: &offset))
        guard keyLen >= minKeyLen else { throw StoreError.tooShort }
        let key = try readBytes(data, count: keyLen, offset: &offset)
        let peerLen = Int(try readUInt16LE(data, offset: &offset))
        let peerData = try readBytes(data, count: peerLen, offset: &offset)
        let nameLen = Int(try readUInt16LE(data, offset: &offset))
        let nameData = try readBytes(data, count: nameLen, offset: &offset)
        let hostData: Data
        if version == payloadVersionV2 {
            let hostLen = Int(try readUInt16LE(data, offset: &offset))
            hostData = try readBytes(data, count: hostLen, offset: &offset)
        } else {
            hostData = Data()
        }
        guard offset == data.count,
              let peerId = String(data: peerData, encoding: .utf8),
              !peerId.isEmpty,
              let rawName = String(data: nameData, encoding: .utf8),
              let rawHost = String(data: hostData, encoding: .utf8)
        else {
            throw StoreError.corrupted
        }
        return Credentials(
            sessionKey: key,
            peerId: peerId,
            deviceName: rawName.isEmpty ? nil : rawName,
            lastLanHost: rawHost.isEmpty ? nil : rawHost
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
        guard offset + 1 <= data.count else { throw StoreError.corrupted }
        defer { offset += 1 }
        return data[data.startIndex + offset]
    }

    private static func readUInt16LE(_ data: Data, offset: inout Int) throws -> UInt16 {
        guard offset + 2 <= data.count else { throw StoreError.corrupted }
        let b0 = UInt16(data[data.startIndex + offset])
        let b1 = UInt16(data[data.startIndex + offset + 1])
        offset += 2
        return b0 | (b1 << 8)
    }

    private static func readUInt32LE(_ data: Data, offset: inout Int) throws -> UInt32 {
        guard offset + 4 <= data.count else { throw StoreError.corrupted }
        var v: UInt32 = 0
        for i in 0..<4 {
            v |= UInt32(data[data.startIndex + offset + i]) << (8 * i)
        }
        offset += 4
        return v
    }

    private static func readBytes(_ data: Data, count: Int, offset: inout Int) throws -> Data {
        guard count >= 0, offset + count <= data.count else { throw StoreError.corrupted }
        let start = data.startIndex + offset
        offset += count
        return Data(data[start..<(start + count)])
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
