import Foundation

/// Splits scrcpy's stdout / stderr byte stream into lines. Holds at most `maxLineBytes` of a
/// partial line; longer lines are dropped whole. Nothing is stored beyond the current line.
public struct ScrcpyLineScanner: Sendable {
    public static let maxLineBytes = 1024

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
    public static func isNoise(_ line: String) -> Bool {
        line.contains("Could not open icon image") || (line.contains("Could not load") && line.hasSuffix("icon"))
    }

    /// Last `ERROR` line if any, otherwise the last non-empty line; icon noise ignored; <= 200 chars.
    public static func summary(of text: String) -> String? {
        let lines = text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !isNoise($0) }
        return (lines.last { $0.hasPrefix("ERROR") } ?? lines.last).map { String($0.prefix(200)) }
    }
}
