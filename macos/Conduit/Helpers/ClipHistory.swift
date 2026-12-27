import CryptoKit
import Foundation

/// What went over the clipboard lately, in memory only (the Linux app's `features/clips.rs`; the rules and
/// their test cases are the same).
///
/// A `Clip` is one text or image with where it came from. `ClipHistory` keeps the last few that passed between
/// the phone and this Mac: at most `maxClips`, `maxBytes` and `maxAge`. Nothing here is written to disk or
/// logged. `ClipRules.classify` decides what may be shown: one-time codes and whatever looks like a password,
/// a key or a card number is masked on screen (`preview`). It can still be copied and sent.
public struct Clip: Identifiable, Sendable, CustomStringConvertible, CustomDebugStringConvertible {
    public enum Side: Sendable { case phone, mac }

    public enum Kind: Sendable {
        case text, link
        /// A one-time code: masked.
        case code
        /// Looks like a password, a key or a card number: masked.
        case secret
        case image

        /// Its content never shows on screen by itself.
        public var isMasked: Bool { self == .code || self == .secret }
    }

    public enum Payload: Sendable {
        case text(String)
        case image(mime: String, data: Data)

        var byteCount: Int {
            switch self {
            case .text(let t): return t.utf8.count
            case .image(_, let d): return d.count
            }
        }

        var digest: SHA256.Digest {
            switch self {
            case .text(let t): return SHA256.hash(data: Data(t.utf8))
            case .image(_, let d): return SHA256.hash(data: d)
            }
        }
    }

    public let id: Int
    public let from: Side
    public let date: Date
    public let kind: Kind
    public let payload: Payload
    let digest: SHA256.Digest

    /// `isPrivate`: the caller already knows it is a one-time code.
    public init(id: Int, from: Side, date: Date, isPrivate: Bool = false, payload: Payload) {
        self.id = id
        self.from = from
        self.date = date
        self.payload = payload
        digest = payload.digest
        switch payload {
        case .image: kind = .image
        case .text(let t): kind = isPrivate ? .code : ClipRules.classify(t)
        }
    }

    /// Never the content: not in logs, not in a debugger's description.
    public var description: String { "Clip(\(from), \(kind), \(payload.byteCount) bytes)" }
    public var debugDescription: String { description }

    /// The text as it may appear on screen: codes and secrets masked, long texts cut. `otp` finds a one-time
    /// code inside a longer text.
    public func preview(otp: (String) -> String?) -> String {
        guard case .text(let raw) = payload else { return "Picture" }
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        switch kind {
        case .code: return ClipRules.maskCode(t)
        case .secret: return String(repeating: "•", count: 12)
        case .link: return ClipRules.plainLink(t)
        case .text, .image:
            guard let code = otp(t), !code.isEmpty else { return ClipRules.cut(t) }
            return ClipRules.cut(ClipRules.maskCode(code, in: t))
        }
    }

    /// "Text, 24 characters", "Image, 1.2 MB". Never content.
    public var summary: String {
        switch (payload, kind) {
        case (.image(_, let d), _): return "Image, \(FormatHelpers.formatBytes(UInt64(d.count)))"
        case (_, .code): return "One-time code, hidden"
        case (_, .secret): return "Looks like a password or key, hidden"
        case (_, .link): return "Link"
        case (.text(let t), _): return "Text, \(t.count == 1 ? "1 character" : "\(t.count) characters")"
        }
    }
}

public enum ClipRules {
    static let previewCharacters = 400

    static func cut(_ t: String) -> String {
        t.count > previewCharacters ? t.prefix(previewCharacters) + "…" : t
    }

    /// The first two letters or digits of a code, the rest as dots; short codes show nothing.
    public static func maskCode(_ code: String) -> String {
        let isPart = { (c: Character) in c.isLetter || c.isNumber }
        let keep = code.filter(isPart).count > 4 ? 2 : 0
        var seen = 0
        return String(code.map { c -> Character in
            guard isPart(c) else { return c }
            seen += 1
            return seen <= keep ? c : "•"
        })
    }

    /// `text` with every occurrence of `code` masked. An occurrence may carry one space or dash between
    /// characters (`482 913`, `482-913`).
    static func maskCode(_ code: String, in text: String) -> String {
        let isGap = { (c: Character) in c.isWhitespace || c == "-" }
        let want = code.filter { !isGap($0) }.map { $0 }
        guard !want.isEmpty else { return text }
        let chars = Array(text)
        /// Where an occurrence that starts at `start` ends.
        func end(from start: Int) -> Int? {
            var i = start
            for (n, w) in want.enumerated() {
                if n > 0, i < chars.count, isGap(chars[i]) { i += 1 }
                guard i < chars.count, chars[i] == w else { return nil }
                i += 1
            }
            return i
        }
        var out = "", i = 0
        while i < chars.count {
            if let e = end(from: i) {
                out += maskCode(String(chars[i..<e]))
                i = e
            } else {
                out.append(chars[i])
                i += 1
            }
        }
        return out
    }

    /// A link without its query, fragment and user part: those often carry keys.
    static func plainLink(_ t: String) -> String {
        let rest = t.range(of: "://").map { t[$0.upperBound...] } ?? t[...]
        let end = rest.firstIndex { $0 == "?" || $0 == "#" } ?? rest.endIndex
        let head = rest[..<end]
        let slash = head.firstIndex(of: "/") ?? head.endIndex
        let host = head[..<slash].split(separator: "@", omittingEmptySubsequences: false).last ?? ""
        let path = head[slash...]
        var out = cut(String(host) + (path == "/" ? "" : String(path)))
        if end < rest.endIndex, !out.hasSuffix("…") { out += out.hasSuffix("/") ? "…" : "/…" }
        return out
    }

    /// What a text is, judged by its shape only.
    public static func classify(_ text: String) -> Clip.Kind {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let single = !t.isEmpty && !t.contains(where: \.isWhitespace)
        let lower = t.lowercased()
        if t.contains("-----BEGIN"), t.contains("PRIVATE KEY") { return .secret }
        if single, lower.hasPrefix("http://") || lower.hasPrefix("https://"), t.utf8.count > 8 { return .link }
        if isCode(t) { return .code }
        if isCardNumber(t) || namesASecret(lower) || (single && isPasswordLike(t)) { return .secret }
        return .text
    }

    /// `482913`, `482 913`, `482-913`, `G-482913`: a code on its own.
    private static func isCode(_ t: String) -> Bool {
        var body = t[...]
        if let dash = t.firstIndex(of: "-") {
            let p = t[..<dash]
            if (1...2).contains(p.count), p.allSatisfy({ $0.isASCII && $0.isUppercase }) { body = t[t.index(after: dash)...] }
        }
        let digits = body.filter(isDigit).count
        let separators = body.filter { $0 == " " || $0 == "-" }.count
        guard digits + separators == body.count, separators <= 1, (4...8).contains(digits), !isYear(body) else { return false }
        guard separators == 1 else { return true }
        let halves = body.split(separator: body.contains(" ") ? " " : "-", omittingEmptySubsequences: false).map(\.count)
        return halves == [3, 3] || halves == [4, 4]
    }

    private static func isDigit(_ c: Character) -> Bool { c.isASCII && c.isNumber }

    private static func isYear(_ t: Substring) -> Bool {
        t.count == 4 && (t.hasPrefix("19") || t.hasPrefix("20"))
    }

    /// 13 to 19 digits, spaced or not, with a valid check digit.
    private static func isCardNumber(_ t: String) -> Bool {
        guard t.allSatisfy({ isDigit($0) || $0 == " " || $0 == "-" }) else { return false }
        let digits = t.compactMap(\.wholeNumberValue)
        guard (13...19).contains(digits.count) else { return false }
        let sum = digits.reversed().enumerated().reduce(0) { sum, item in
            let d = item.offset % 2 == 1 ? item.element * 2 : item.element
            return sum + (d > 9 ? d - 9 : d)
        }
        return sum % 10 == 0
    }

    /// "password: …", "API_KEY=…": the text says so itself.
    private static func namesASecret(_ lower: String) -> Bool {
        let names = ["password", "passwd", "passphrase", "passwort", "secret", "api key", "api_key", "apikey", "access_token"]
        return lower.split(whereSeparator: \.isNewline).contains { line in
            guard let i = line.firstIndex(where: { $0 == ":" || $0 == "=" }) else { return false }
            let key = line[..<i].trimmingCharacters(in: .whitespaces)
            let value = line[line.index(after: i)...].trimmingCharacters(in: .whitespaces)
            return key.utf8.count <= 48 && !value.isEmpty && names.contains(where: key.contains)
        }
    }

    /// One word that reads like a generated password or a token.
    private static func isPasswordLike(_ t: String) -> Bool {
        let prefixes = ["ghp_", "gho_", "github_pat_", "glpat-", "sk-", "sk_live_", "AKIA", "eyJ", "xoxb-", "xoxp-"]
        let length = t.count
        if length >= 16, prefixes.contains(where: t.hasPrefix) { return true }
        guard (8...256).contains(length), !looksOrdinary(t) else { return false }
        let digit = t.contains(where: isDigit)
        let kinds = [t.contains(where: \.isUppercase), t.contains(where: \.isLowercase), digit, t.contains(where: isPunctuation)]
        switch kinds.filter({ $0 }).count {
        case 4: return true
        // "Platform4" is a word with a number; "aB3dE5fG7h" is not.
        case 3: return changes(t) >= 4
        default: return length >= 32 && digit && changes(t) >= 6
        }
    }

    private static func isPunctuation(_ c: Character) -> Bool {
        guard let a = c.asciiValue else { return false }
        return (33...126).contains(a) && !c.isLetter && !c.isNumber
    }

    /// An address, a path, a version, a domain or a file name.
    private static func looksOrdinary(_ t: String) -> Bool {
        if t.hasPrefix("/") || t.hasPrefix("~/") || t.hasPrefix("./") || t.contains("://") { return true }
        let mail = t.split(separator: "@", omittingEmptySubsequences: false)
        if mail.count == 2, !mail[0].isEmpty, mail[1].contains(".") { return true }
        if let dot = t.lastIndex(of: "."), dot > t.startIndex {
            let ext = t[t.index(after: dot)...]
            if (1...5).contains(ext.count), ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }),
               t.allSatisfy({ $0.isLetter || $0.isNumber || ".-_/".contains($0) }) { return true }
        }
        return t.count == 36 && t.split(separator: "-", omittingEmptySubsequences: false).map(\.count) == [8, 4, 4, 4, 12]
    }

    /// How often the kind of character changes along `t`.
    private static func changes(_ t: String) -> Int {
        let kinds = t.map { c -> Int in
            if isDigit(c) { return 0 }
            if c.isUppercase { return 1 }
            return c.isLetter ? 2 : 3
        }
        return zip(kinds, kinds.dropFirst()).filter { $0 != $1 }.count
    }
}

/// The last clips, newest first.
public struct ClipHistory: Sendable {
    public static let maxClips = 20
    /// Images included.
    public static let maxBytes = 16 * 1024 * 1024
    public static let maxAge: TimeInterval = 60 * 60

    public private(set) var clips: [Clip] = []

    public init() {}

    /// Puts `clip` first. The same content again moves up instead of appearing twice.
    public mutating func push(_ clip: Clip) {
        clips.removeAll { $0.digest == clip.digest }
        clips.insert(clip, at: 0)
        var sum = 0
        let fits = clips.prefix(Self.maxClips).prefix { c in
            sum += c.payload.byteCount
            return sum <= Self.maxBytes
        }
        clips = Array(fits)
    }

    /// Drops what is too old. `true` when something went.
    @discardableResult
    public mutating func expire(now: Date) -> Bool {
        let had = clips.count
        clips.removeAll { now.timeIntervalSince($0.date) >= Self.maxAge }
        return clips.count != had
    }

    public mutating func remove(_ id: Int) { clips.removeAll { $0.id == id } }

    public mutating func clear() { clips = [] }
}
