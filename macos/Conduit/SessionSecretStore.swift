import Foundation

/// Loads the 32-byte session secret shared with the phone.
/// Stored as a raw file readable only by the current user; never passed on a command line.
/// (Pairing/Keychain provisioning arrives in a later slice.)
enum SessionSecretStore {
    enum StoreError: Error, LocalizedError {
        case missing(URL)
        case insecurePermissions(URL)
        case tooShort

        var errorDescription: String? {
            switch self {
            case .missing(let url): return "No session key at \(url.path)"
            case .insecurePermissions(let url): return "Session key \(url.path) must be mode 0600"
            case .tooShort: return "Session key must be at least 16 bytes"
            }
        }
    }

    static var fileURL: URL {
        FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Conduit", isDirectory: true)
            .appendingPathComponent("session.key")
    }

    static func load(from url: URL = fileURL) throws -> Data {
        guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path) else {
            throw StoreError.missing(url)
        }
        let mode = (attrs[.posixPermissions] as? NSNumber)?.intValue ?? 0
        guard mode & 0o077 == 0 else { throw StoreError.insecurePermissions(url) }
        let data = try Data(contentsOf: url)
        guard data.count >= 16 else { throw StoreError.tooShort }
        return data
    }
}
