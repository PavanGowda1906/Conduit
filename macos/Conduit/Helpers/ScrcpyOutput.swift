import Foundation

/// Splits scrcpy's stdout / stderr byte stream into lines. Holds at most `maxLineBytes` of a
/// partial line; longer lines are dropped whole. Nothing is stored beyond the current line.
public struct ScrcpyLineScanner: Sendable {
    /// Room for a dropped file's path with every byte encoded (`DroppedFile`).
    public static let maxLineBytes = 4096

    private var pending: [UInt8] = []
    private var discarding = false

    public init() {}

    /// Complete lines in `chunk` (CR and LF stripped). A trailing partial line waits for the next chunk.
    public mutating func feed(_ chunk: Data) -> [String] {
        var lines: [String] = []
        for byte in chunk {
            if byte == 0x0A {
                if !discarding {
                    if pending.last == 0x0D { pending.removeLast() }
                    lines.append(String(decoding: pending, as: UTF8.self))
                }
                pending.removeAll(keepingCapacity: true)
                discarding = false
            } else if !discarding {
                pending.append(byte)
                if pending.count > Self.maxLineBytes {
                    pending.removeAll(keepingCapacity: true)
                    discarding = true
                }
            }
        }
        return lines
    }
}

public enum ScrcpyLog {
    /// The bundled client cannot find its window icons: two lines at every start, and two more
    /// for the "disconnected" icon when the phone goes away (`Could not load disconnected icon`).
    /// And one because `SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS` is set for it (`ScrcpySessionManager.environment`).
    public static func isNoise(_ line: String) -> Bool {
        line.contains("Could not allow joystick background events") || line.contains("Could not open icon image") || (line.contains("Could not load") && line.hasSuffix("icon"))
    }

    private static let soundNeedsUnlocking = "audio capture must be started in the foreground"
    public static let lockedPhoneKeepsSound = "Android 11 gives out its sound only while the phone is unlocked. Unlock it, then choose this Mac again."

    /// Last `ERROR` line if any, otherwise the last non-empty line; icon noise ignored; <= 200 chars.
    public static func summary(of text: String) -> String? {
        let lines = text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !isNoise($0) }
        guard let line = lines.last(where: { $0.hasPrefix("ERROR") }) ?? lines.last else { return nil }
        // A window goes on without the sound and may end much later, for a reason of its own.
        let isAboutSound = line.contains("Demuxer error") || line.contains(soundNeedsUnlocking)
        if isAboutSound, text.contains(soundNeedsUnlocking) { return lockedPhoneKeepsSound }
        return String(line.prefix(200))
    }
}
