import Foundation
import Testing
@testable import ConduitHelpers

/// The cases of the Linux app's `features/clips.rs`.
@Suite struct ClipHistoryTests {
    private let start = Date(timeIntervalSince1970: 1_000_000)

    private func text(_ id: Int, _ t: String, after seconds: TimeInterval = 0) -> Clip {
        Clip(id: id, from: .phone, date: start + seconds, payload: .text(t))
    }

    @Test(arguments: ["482913", "482 913", "482-913", "G-482913", "4821", "1234 5678"])
    func codesAreRecognised(_ t: String) { #expect(ClipRules.classify(t) == .code) }

    @Test(arguments: [
        "Tr0ub4dor&3xY!", "aB3dE5fG7h", "ghp_0123456789abcdefABCDEF", "4111 1111 1111 1111", "password: hunter2",
        "API_KEY=abc", "-----BEGIN OPENSSH PRIVATE KEY-----\nabc",
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    ])
    func secretsAreRecognised(_ t: String) { #expect(ClipRules.classify(t) == .secret) }

    @Test(arguments: [
        "Platform 4, coach B, 18:25", "2026", "hello", "Platform4", "ana@example.com",
        "/home/me/Report_2026-Final.pdf", "Report_2026-Final.pdf", "Password reset instructions",
        "123e4567-e89b-12d3-a456-426614174000", "",
    ])
    func ordinaryTextStaysText(_ t: String) { #expect(ClipRules.classify(t) == .text) }

    @Test func linksAreLinks() { #expect(ClipRules.classify("https://example.com/a?token=1") == .link) }

    @Test func previewsNeverShowCodesSecretsOrQueries() {
        let none: (String) -> String? = { _ in nil }
        #expect(text(1, "482913").preview(otp: none) == "48••••")
        #expect(text(1, "4821").preview(otp: none) == "••••")
        #expect(!text(1, "Tr0ub4dor&3xY!").preview(otp: none).contains("T"))
        #expect(text(1, "https://me:pw@example.com/doc?key=abc").preview(otp: none) == "example.com/doc/…")
        #expect(text(1, "https://example.com/").preview(otp: none) == "example.com")
        let mail = text(1, "Your sign-in code is 482913").preview { _ in "482913" }
        #expect(mail == "Your sign-in code is 48••••")
        let spaced = text(1, "Code 482 913 or 482-913, not 48291").preview { _ in "482913" }
        #expect(spaced == "Code 48• ••• or 48•-•••, not 48291")
        let known = Clip(id: 1, from: .mac, date: start, isPrivate: true, payload: .text("ab12cd"))
        #expect(known.kind == .code && known.preview(otp: none) == "ab••••")
        #expect(!"\(text(1, "482913"))".contains("482913") && !String(reflecting: text(1, "482913")).contains("482913"))
        #expect(text(1, String(repeating: "x", count: 900)).preview(otp: none).count == 401)
    }

    @Test func summariesNeverShowContent() {
        #expect(text(1, "hello").summary == "Text, 5 characters")
        #expect(text(1, "a").summary == "Text, 1 character")
        #expect(text(1, "482913").summary == "One-time code, hidden")
        #expect(text(1, "password: x").summary == "Looks like a password or key, hidden")
        #expect(text(1, "https://example.com").summary == "Link")
    }

    @Test func theHistoryIsShortYoungAndWithoutRepeats() {
        var h = ClipHistory()
        for i in 0..<30 { h.push(text(i, "clip \(i)", after: Double(i))) }
        #expect(h.clips.count == ClipHistory.maxClips)
        h.push(text(99, "clip 25", after: 40))
        #expect(h.clips.count == ClipHistory.maxClips && h.clips.first?.id == 99)
        let early = h.expire(now: start + ClipHistory.maxAge + 9), late = h.expire(now: start + ClipHistory.maxAge + 11)
        #expect(!early, "nothing is that old yet")
        #expect(late)
        h.remove(99)
        #expect(!h.clips.contains { $0.id == 99 })
        h.clear()
        for i in 0..<4 {
            let bytes = Data(repeating: UInt8(i), count: 7 << 20)
            h.push(Clip(id: i, from: .phone, date: start, payload: .image(mime: "image/png", data: bytes)))
        }
        #expect(h.clips.map(\.id) == [3, 2], "bounded by bytes")
        h.clear()
        #expect(h.clips.isEmpty)
    }
}
