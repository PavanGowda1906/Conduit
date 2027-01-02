import Foundation

/// The commands of the call helper on the phone (`linux/crates/conduit-mirror/call-helper`): it hands this Mac the sound
/// of a running call and takes the Mac's microphone into it. It runs as the adb shell for as long as this Mac holds the
/// other end of its input, and removes its own file when it ends.
public struct CallSoundCommand: Equatable, Sendable {
    /// Eight hexadecimal digits, one per run.
    public let id: String

    public init(id: UInt32) {
        let hex = String(id, radix: 16)
        self.id = String(repeating: "0", count: 8 - hex.count) + hex
    }

    public var file: String { "/data/local/tmp/conduit-call-\(id).jar" }
    public var checksum: [String] { ["sha256sum", file] }
    /// What this phone allows (`CallSoundAbility`). It also turns the microphone on again if an earlier run was killed.
    public var can: String { "CLASSPATH=\(file) app_process / io.conduit.call.Main can" }
    /// When the connection breaks the phone hangs up on its programs; this one first turns the microphone on again.
    public var run: String { "trap '' HUP; CLASSPATH=\(file) exec app_process / io.conduit.call.Main run id=\(id)" }
}

/// What a phone allows with the sound of its calls, by its own answer.
public struct CallSoundAbility: Equatable, Sendable {
    public let sdk: Int
    public let canRecord, canTalk: Bool

    /// `conduit-call sdk=36 take=1 talk=1`, perhaps after lines of the phone's own.
    public init?(_ output: String) {
        for line in output.split(whereSeparator: \.isNewline) {
            let words = line.split(separator: " ")
            guard words.first == "conduit-call" else { continue }
            let values = Dictionary(words.dropFirst().compactMap { word -> (String, Int)? in
                let pair = word.split(separator: "=")
                return pair.count == 2 ? Int(pair[1]).map { (String(pair[0]), $0) } : nil
            }, uniquingKeysWith: { a, _ in a })
            guard let sdk = values["sdk"], let take = values["take"], let talk = values["talk"] else { return nil }
            (self.sdk, canRecord, canTalk) = (sdk, take == 1, talk == 1)
            return
        }
        return nil
    }

    /// In Settings: what there is, or why not.
    public var line: String {
        let talk = sdk < 33 ? "To talk through this Mac the phone needs Android 13 or newer"
            : "This phone lets no computer talk in its calls"
        if canTalk {
            return canRecord ? "While you are in a call: Record, and Talk on this Mac with its microphone and speakers"
                : "While you are in a call: Talk on this Mac with its microphone and speakers. This phone lets no computer record its calls"
        }
        if canRecord { return "While you are in a call: Record. \(talk)" }
        return sdk < 30 ? "To record calls the phone needs Android 11 or newer, to talk through this Mac Android 13"
            : "This phone keeps the sound of its calls to itself"
    }

    public static let unknown = "Shows once the phone is connected with the cable or Screen over Wi-Fi is on"
    public static let off = "Off. The buttons for it don't show during a call"
    public static let noAlerts = "Needs Call alerts"
}

/// How the sound of the running call stands on this Mac.
public struct CallSound: Equatable, Sendable {
    /// Whose microphone and speaker the call uses.
    public enum Place: Sendable { case phone, moving, mac }

    public var canRecord = false
    public var canTalk = false
    public var place = Place.phone
    /// The user muted themselves on this Mac.
    public var isMuted = false
    /// The file is open and sound has come.
    public var recordingSince: Date?
    /// Asked for, no sound yet.
    public var isStarting = false

    public init() {}

    public var isRecording: Bool { recordingSince != nil || isStarting }
    /// Then the panel stays: nobody may forget that a microphone or a recording is on.
    public var isActive: Bool { place != .phone || isRecording }

    /// The phone's buttons as they are while the Mac has the call: its microphone is off for good reason, and where the
    /// phone would play doesn't matter.
    public func buttons(_ phone: CallButtons?) -> CallButtons? {
        guard place != .phone else { return phone }
        // An older phone app has no buttons, but this microphone is the Mac's own.
        var b = phone ?? CallButtons()
        (b.canMute, b.isMuted, b.place, b.places) = (true, isMuted, nil, [])
        return b
    }

    /// How long it has been recorded.
    public func recorded(now: Date) -> String? { recordingSince.map { CallClock.text(since: $0, now: now) } }

    /// "Record calls, talk through this Mac" in Settings: on until the user turns it off, as nothing starts without a click.
    public static func isWanted(in defaults: UserDefaults = .standard) -> Bool {
        defaults.object(forKey: DefaultsKey.callSound.rawValue) as? Bool ?? true
    }

    /// Before the first recording.
    public static func question(folder: String) -> String {
        "Both sides of the call are saved to a file on this Mac, in \(folder). In many places you must tell the other person first; Conduit doesn't do "
            + "that for you."
    }

    /// `Movies › Conduit`, or its last two parts outside the user's own folder.
    public static func name(of folder: URL, home: URL) -> String {
        let all = folder.standardizedFileURL.pathComponents, own = home.standardizedFileURL.pathComponents
        let parts = all.starts(with: own) && all.count > own.count ? Array(all.dropFirst(own.count)) : Array(all.dropFirst().suffix(2))
        return parts.isEmpty ? "/" : parts.joined(separator: " › ")
    }
    public static let noSound = "The phone gave out no sound of this call, so nothing was saved"
    public static let microphoneRefused = "macOS keeps the microphone from Conduit. Switch it on under Privacy & Security › Microphone, then try again."
    public static let noWay = "This phone did not let the Mac into the call. It goes on as before."
    public static let lost = "The connection to the phone broke. The call goes on there, with its own microphone."
    public static let waiting = "The phone doesn't hear this Mac right now, so its own microphone is on"
}

/// Records from the helper: one byte for the kind, two for the length, then the content (`Wire.java`).
public struct CallSoundReader: Sendable {
    public enum News: UInt8, Sendable { case microphoneOff = 1, microphoneOn, cannotTake, cannotGive, callIsOver }

    /// 48000 samples a second, one channel.
    public enum Record: Equatable, Sendable {
        case both([Int16])
        case other([Int16])
        case news(News)
    }

    static let start = Data("conduit-call 1\n".utf8)
    static let longest = 3840
    private var waiting = Data()
    private var hasStarted = false

    public init() {}

    /// Nil: this is not the helper talking, and nothing after it can be trusted.
    public mutating func feed(_ data: Data) -> [Record]? {
        waiting.append(data)
        if !hasStarted {
            guard let range = waiting.range(of: Self.start) else { return waiting.count > 65536 ? nil : [] }
            waiting.removeSubrange(waiting.startIndex..<range.upperBound)
            hasStarted = true
        }
        var records: [Record] = []
        var bytes = waiting[...]
        while bytes.count >= 3 {
            let i = bytes.startIndex
            let (kind, length) = (bytes[i], Int(bytes[i + 1]) << 8 | Int(bytes[i + 2]))
            guard length <= Self.longest else { return nil }
            guard bytes.count >= 3 + length else { break }
            let content = bytes[(i + 3)..<(i + 3 + length)]
            switch (kind, length) {
            case (UInt8(ascii: "B"), _) where length % 2 == 0: records.append(.both(Self.samples(content)))
            case (UInt8(ascii: "O"), _) where length % 2 == 0: records.append(.other(Self.samples(content)))
            // A newer helper may know more.
            case (UInt8(ascii: "N"), 1): if let n = News(rawValue: content[content.startIndex]) { records.append(.news(n)) }
            default: return nil
            }
            bytes = bytes[(i + 3 + length)...]
        }
        waiting = Data(bytes)
        return records
    }

    private static func samples(_ d: Data) -> [Int16] {
        d.withUnsafeBytes { raw in (0..<raw.count / 2).map { Int16(littleEndian: raw.loadUnaligned(fromByteOffset: 2 * $0, as: Int16.self)) } }
    }
}

/// Records to the helper.
public enum CallSoundWriter {
    public enum Mode: UInt8, Sendable { case rest, record, talk }

    public static func mode(_ mode: Mode) -> Data { Data([UInt8(ascii: "M"), 0, 1, mode.rawValue]) }
    public static func quiet(_ on: Bool) -> Data { Data([UInt8(ascii: "Q"), 0, 1, on ? 1 : 0]) }

    /// At most 40 ms.
    public static func voice(_ samples: [Int16]) -> Data {
        let samples = samples.prefix(CallSoundReader.longest / 2)
        let length = samples.count * 2
        var d = Data(capacity: 3 + length)
        d.append(contentsOf: [UInt8(ascii: "V"), UInt8(length >> 8), UInt8(length & 255)])
        for s in samples { withUnsafeBytes(of: s.littleEndian) { d.append(contentsOf: $0) } }
        return d
    }
}

/// Sound on its way from one clock to another: it starts with a little in hand, and leaves out what has piled up during a
/// pause, or everything after it would come late.
public struct SoundQueue: Sendable {
    private let start, limit: Int
    private var ring: [Int16]
    private var first = 0
    public private(set) var count = 0
    private var isFilling = true

    /// In samples: what it gathers before it gives any, and the most it keeps.
    public init(start: Int, limit: Int) {
        (self.start, self.limit) = (start, max(limit, start, 1))
        ring = [Int16](repeating: 0, count: self.limit)
    }

    public mutating func put(_ samples: UnsafeBufferPointer<Int16>) {
        let samples = samples.suffix(limit)
        if count + samples.count > limit {
            // Down to what a fresh start has, not just under the limit: else it would cut again and again.
            let keep = min(max(0, start - samples.count), count)
            first = (first + count - keep) % limit
            count = keep
        }
        for s in samples {
            ring[(first + count) % limit] = s
            count += 1
        }
        if count >= start { isFilling = false }
    }

    public mutating func put(_ samples: [Int16]) { samples.withUnsafeBufferPointer { put($0) } }

    /// The next `n`, silence where there is none.
    public mutating func take(_ n: Int, _ each: (Int, Int16) -> Void) {
        let ready = isFilling ? 0 : min(n, count)
        for i in 0..<ready {
            each(i, ring[first])
            ring[first] = 0
            first = (first + 1) % limit
        }
        count -= ready
        for i in ready..<max(ready, n) { each(i, 0) }
        if ready < n { isFilling = true }
    }

    public mutating func take(_ n: Int) -> [Int16] {
        var out = [Int16](repeating: 0, count: n)
        take(n) { out[$0] = $1 }
        return out
    }

    /// Nothing of a call stays in memory.
    public mutating func clear() {
        for i in ring.indices { ring[i] = 0 }
        (first, count, isFilling) = (0, 0, true)
    }

    /// Both voices in one file.
    public static func mix(_ a: [Int16], _ b: [Int16]) -> [Int16] {
        zip(a, b).map { Int16(clamping: Int($0) + Int($1)) }
    }
}
