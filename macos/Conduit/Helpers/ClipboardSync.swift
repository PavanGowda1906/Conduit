import AppKit
import CryptoKit

/// Clipboard Auto-Sync decisions and the heavy per-copy work, kept off the main actor (HANDOFF
/// Task 12, senior review R-45). Contents are never logged.
public enum ClipboardSync {
    /// The 0.75 s pasteboard poll runs only while it can send something: Auto-Sync on and a
    /// phone connected. Disconnected or off, no timer wakes the app.
    public static func pollerShouldRun(autoSyncEnabled: Bool, connected: Bool) -> Bool {
        autoSyncEnabled && connected
    }

    /// What the poll read from the pasteboard on the main actor: raw bytes only, nothing decoded.
    public enum Raw: Sendable, Equatable {
        case text(String)
        case png(Data)
        case tiff(Data)
    }

    /// A payload ready to send, with its digest (for the echo guard and duplicate check).
    public enum Encoded: Sendable, Equatable {
        case text(String)
        case image(mime: String, data: Data)
    }

    /// TIFF decode, PNG encode and SHA-256. Run it in a detached task: for a large image this is
    /// tens of milliseconds that used to stall the main actor on every copy.
    public static func encode(_ raw: Raw) -> (payload: Encoded, digest: SHA256.Digest)? {
        switch raw {
        case .text(let s):
            return (.text(s), SHA256.hash(data: Data(s.utf8)))
        case .png(let data):
            return (.image(mime: "image/png", data: data), SHA256.hash(data: data))
        case .tiff(let data):
            guard let png = pngData(fromTIFF: data) else { return nil }
            return (.image(mime: "image/png", data: png), SHA256.hash(data: png))
        }
    }

    public static func pngData(fromTIFF tiff: Data) -> Data? {
        guard let rep = NSBitmapImageRep(data: tiff) else { return nil }
        return rep.representation(using: .png, properties: [:])
    }

    /// After the off-main encode: send only if the pasteboard is still the one that was read, the
    /// phone is still connected, and it is not what was last sent.
    public static func shouldSend(readAtChangeCount: Int, changeCountNow: Int, connected: Bool,
                                  digest: SHA256.Digest, lastSent: SHA256.Digest?) -> Bool {
        readAtChangeCount == changeCountNow && connected && digest != lastSent
    }
}
