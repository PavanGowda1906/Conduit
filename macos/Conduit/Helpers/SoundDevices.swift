import Foundation

/// Something this Mac can listen or play with.
public struct SoundDevice: Equatable, Hashable, Identifiable, Sendable {
    /// Core Audio's name for it, the same after it was unplugged and after a restart.
    public let id: String
    public let name: String
    /// Built into this Mac.
    public let isOwn: Bool

    public init(id: String, name: String, isOwn: Bool = false) { (self.id, self.name, self.isOwn) = (id, name, isOwn) }

    /// Where there is little room.
    public var short: String { isOwn ? "This Mac" : name }

    /// Kept as two words, so that one that isn't there still has its name.
    public init?(saved: [String]?) {
        guard let saved, saved.count == 2, !saved[0].isEmpty else { return nil }
        self.init(id: saved[0], name: saved[1])
    }

    public var saved: [String] { [id, name] }

    /// Tells FineTune to play an app's sound here.
    public func fineTune(app: String) -> URL? {
        var address = URLComponents()
        (address.scheme, address.host) = ("finetune", "set-device")
        address.queryItems = [URLQueryItem(name: "app", value: app), URLQueryItem(name: "device", value: id)]
        return address.url
    }

    /// While Conduit has the microphone, macOS gives every speaker an input too, for the echo, and keeps it. Such an input has the kind of the speaker
    /// it belongs to, or none (0); `wasOne`: the device could listen before.
    public static func isMicrophone(inputs: [UInt32], outputs: [UInt32], wasOne: Bool) -> Bool {
        !inputs.isEmpty && (wasOne || inputs.contains { $0 != 0 && !outputs.contains($0) })
    }
}

/// The devices for one direction, and the one the user wants for calls.
public struct SoundDeviceChoice: Equatable, Sendable {
    public var all: [SoundDevice]
    /// What macOS uses.
    public var usual: SoundDevice?
    /// Nil: whatever macOS uses.
    public var wanted: SoundDevice?

    public init(all: [SoundDevice] = [], usual: SoundDevice? = nil, wanted: SoundDevice? = nil) {
        (self.all, self.usual, self.wanted) = (all, usual, wanted)
    }

    /// It was unplugged or is out of reach. The choice stays for when it is back.
    public var isMissing: Bool { wanted.map { w in !all.contains { $0.id == w.id } } ?? false }

    /// Nil: macOS decides.
    public var used: SoundDevice? { isMissing ? nil : wanted.flatMap { w in all.first { $0.id == w.id } } }

    /// The one a call has now.
    public var name: String { (used ?? usual)?.name ?? "None" }
    public var short: String { (used ?? usual)?.short ?? "None" }

    public static let asMac = "Same as macOS"
    /// `Same as macOS (Built-in Speakers)`
    public var usualTitle: String { usual.map { "\(Self.asMac) (\($0.name))" } ?? Self.asMac }
    public var missingTitle: String? { isMissing ? wanted.map { "\($0.name), not connected" } : nil }

    /// In a call, when the chosen one has gone.
    public func goneLine(_ use: String) -> String? {
        isMissing ? wanted.map { "\($0.name) is not connected, so the call \(use) \(name)" } : nil
    }
}
