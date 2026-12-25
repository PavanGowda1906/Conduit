import Foundation

/// Some phones have a video chip that Android cannot use (first seen on a Galaxy J6 with ArrowOS 11,
/// 2026-12-25: its encoders may not open the picture converter, so they fail on the first frame).
/// Android's own encoder runs on the processor instead: slower, but it works. It is chosen by the
/// failure, never by the phone's model.
public enum SoftwareEncoder {
    public static let failuresNeeded = 2
    public static let startWindow: TimeInterval = 15

    /// Android's H.264 encoder in the output of scrcpy's `--list-encoders`.
    public static func pick(fromListing text: String) -> String? {
        let names = text.split(whereSeparator: \.isNewline).compactMap { line -> String? in
            let words = line.split(separator: " ")
            guard words.contains("--video-codec=h264"),
                  let word = words.first(where: { $0.hasPrefix("--video-encoder=") }) else { return nil }
            let name = String(word.dropFirst("--video-encoder=".count))
            return isValidName(name) ? name : nil
        }
        return names.first { $0.hasPrefix("c2.android.") } ?? names.first { $0.hasPrefix("OMX.google.") }
    }

    public static func isValidName(_ name: String) -> Bool {
        !name.isEmpty && name.utf8.count <= 64
            && name.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "._-".contains($0)) }
    }

    /// scrcpy answers a first failure by asking for a size the encoder can do. A second one right
    /// after the start means the encoder does not work at all, and each try restarts the phone's
    /// media service.
    public static func shouldTakeOver(failures: Int, secondsSinceStart: TimeInterval, alreadyUsed: Bool,
                                      isRecording: Bool) -> Bool {
        failures >= failuresNeeded && secondsSinceStart <= startWindow && !alreadyUsed && !isRecording
    }
}

/// Which phones need it, by peer id. Kept for a month: a system update may repair the video chip.
public struct SoftwareEncoderMemory: Codable, Equatable, Sendable {
    private struct Entry: Codable, Equatable, Sendable {
        var name: String
        var since: Date
    }

    public static let lifetime: TimeInterval = 30 * 86_400
    private var phones: [String: Entry] = [:]

    public init() {}

    public init(data: Data?) {
        self = data.flatMap { try? JSONDecoder().decode(Self.self, from: $0) } ?? Self()
    }

    public var data: Data? { try? JSONEncoder().encode(self) }

    public func name(for peerId: String, at now: Date) -> String? {
        guard let e = phones[peerId], SoftwareEncoder.isValidName(e.name),
              (0..<Self.lifetime).contains(now.timeIntervalSince(e.since)) else { return nil }
        return e.name
    }

    public mutating func remember(_ name: String, for peerId: String, at now: Date) {
        guard SoftwareEncoder.isValidName(name) else { return }
        phones[peerId] = Entry(name: name, since: now)
    }

    public mutating func forget(_ peerId: String) { phones[peerId] = nil }
}
