import ConduitHelpers
import Foundation

/// Tells whose rotating Bonjour tag a record carries, for every paired phone. Made from the keys that come
/// along whenever the Keychain item is read or written for the phone in use (`PhoneVault.onKeys`): it never
/// reads the Keychain itself. Holds what `BleLink` derives from a key, not the key.
final class PhoneLinks: @unchecked Sendable {
    private let lock = NSLock()
    private var links: [String: BleLink] = [:]

    /// Every phone's `PairingSecretPayload` bytes; not kept.
    func update(_ payloads: [String: Data]) {
        var next: [String: BleLink] = [:]
        for (peerId, payload) in payloads {
            guard var phone = try? PairingSecretPayload.decode(payload) else { continue }
            next[peerId] = try? BleLink(secret: phone.sessionKey)
            phone.wipe()
        }
        lock.lock()
        links = next
        lock.unlock()
    }

    func owner(ofTag tag: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return links.first { $0.value.matchesMdnsTag(tag: tag) }?.key
    }
}
