import Foundation
import Security

/// The login Keychain, one generic password per account name.
public struct KeychainItems: SecretItems {
    /// The Keychain refused.
    public struct Failure: Error, Equatable {
        public let status: OSStatus
    }

    private let service: String

    public init(service: String) {
        self.service = service
    }

    private func query(_ account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
        ]
    }

    public func read(_ account: String) throws -> Data? {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw Failure(status: status) }
        guard let data = result as? Data else { throw Failure(status: errSecDecode) }
        return data
    }

    /// Attributes only: never asks the user for access to the secret.
    public func tag(_ account: String) throws -> String? {
        var q = query(account)
        q[kSecReturnAttributes as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(q as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw Failure(status: status) }
        return (result as? [String: Any])?[kSecAttrComment as String] as? String ?? ""
    }

    /// F-22: delete, then add. Updating in place would keep the item's access list, so a tool once
    /// granted "Always Allow" (for example `/usr/bin/security`, run by the probe) could keep
    /// reading every later pairing's key without a prompt. A fresh item starts with only this app
    /// on its list. `PhoneVault` never overwrites the only item of a key, so a failed add loses none.
    public func write(_ account: String, _ data: Data, tag: String) throws {
        try remove(account)
        var q = query(account)
        q[kSecAttrLabel as String] = "Conduit Session Key"
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        if !tag.isEmpty { q[kSecAttrComment as String] = tag }
        q[kSecValueData as String] = data
        let status = SecItemAdd(q as CFDictionary, nil)
        guard status == errSecSuccess else { throw Failure(status: status) }
    }

    public func remove(_ account: String) throws {
        let status = SecItemDelete(query(account) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw Failure(status: status)
        }
    }
}
