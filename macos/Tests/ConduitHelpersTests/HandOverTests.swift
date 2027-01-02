import AppKit
import ImageIO
import Testing
import UniformTypeIdentifiers
@testable import ConduitHelpers

/// `hand_over.rs` has the same tests.
@Suite struct HandOverTests {
    @Test func whatTheWindowReports() {
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: paste") == .pasted)
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: drag over") == .dragged(over: true))
        #expect(ScrcpyNotice.parse(line: "INFO: Conduit: drag end") == .dragged(over: false))
        #expect(ScrcpyNotice.parse(line: "Conduit: drop 5000 2500 /a/My%20caf%C3%A9%0A100%25.pdf")
            == .dropped(DroppedFile(path: "/a/My café\n100%.pdf", x: 0.5, y: 0.25)))
        // Beside the picture: the file still counts, the place does not.
        #expect(ScrcpyNotice.parse(line: "Conduit: drop -1 -1 /a/b") == .dropped(DroppedFile(path: "/a/b")))
        #expect(ScrcpyNotice.parse(line: "Conduit: drop 1 2 a/b") == nil)
        #expect(ScrcpyNotice.parse(line: "Conduit: drop 1 /a/b") == nil)
    }

    /// Every byte of a path of the longest kind takes three characters.
    @Test func theLongestPathFitsOnALine() {
        let path = "/" + String(repeating: "é", count: 511)
        let line = "Conduit: drop 1 2 " + path.utf8.map { $0 == 0x2F ? "/" : String(format: "%%%02X", $0) }.joined()
        var scanner = ScrcpyLineScanner()
        #expect(scanner.feed(Data((line + "\n").utf8)).compactMap(ScrcpyNotice.parse(line:)) == [.dropped(DroppedFile(path: path, x: 0.0001, y: 0.0002))])
    }

    @Test func theCommand() throws {
        let odd = "/Download/Conduit/it's 100% \"ok\"; rm -rf $HOME `x` \u{1F600}.pdf"
        let command = try PhoneShellCommand.handOver(.files([odd, "/Download/Conduit/b.png"]), display: 7, id: "A-1")
        #expect(command.count == 8 && command.last == PhoneShellCommand.handOverScript)
        #expect(Array(command[0..<5]) == ["set", "--", "7", "-", "A-1"] && command[6] == ";")
        let list = command[5].split(separator: ",")
        #expect(list.count == 2 && command[5].utf8.allSatisfy { UInt8(ascii: "0") <= $0 || $0 == UInt8(ascii: "-") || $0 == UInt8(ascii: ",") })
        let first = list[0].replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let padded = first + String(repeating: "=", count: (4 - first.count % 4) % 4)
        #expect(Data(base64Encoded: padded).map { String(decoding: $0, as: UTF8.self) } == odd)
        #expect(try PhoneShellCommand.handOver(.picture, to: "com.whatsapp", display: 0, id: "a").prefix(6)
            == ["set", "--", "0", "com.whatsapp", "a", "picture"])
    }

    @Test func theCommandRefuses() {
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.handOver(.picture, to: "a.b; reboot", display: 0, id: "a") }
        #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.handOver(.picture, display: -1, id: "a") }
        for id in ["", "a b", "$(x)", String(repeating: "a", count: 41)] {
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.handOver(.picture, display: 0, id: id) }
        }
        for paths in [[], ["/DCIM/a.jpg"], Array(repeating: "/Download/Conduit/a", count: 51)] {
            #expect(throws: PhoneShellCommand.Failure.self) { try PhoneShellCommand.handOver(.files(paths), display: 0, id: "a") }
        }
    }

    @Test func whatThePhoneAnswers() {
        #expect(HandOver.Outcome.parse("TOOK com.whatsapp\r\n") == .taken("com.whatsapp"))
        #expect(HandOver.Outcome.parse("warning\nOPENED a.b\n") == .opened("a.b"))
        #expect(HandOver.Outcome.parse("NONE a.b") == .refused("a.b"))
        #expect(HandOver.Outcome.parse("FAILED a.b") == .failed("a.b"))
        #expect(HandOver.Outcome.parse("OTHER a.b") == .otherProfile("a.b"))
        #expect(HandOver.Outcome.parse("NOAPP") == .noApp && HandOver.Outcome.parse("OLD") == .phoneAppTooOld)
        #expect(HandOver.Outcome.parse("") == nil && HandOver.Outcome.parse("sh: inaccessible") == nil)
    }

    @Test func whatIsSaid() {
        let one = HandOver.Item.files(["/Download/Conduit/a.pdf"])
        for seen in [HandOver.Outcome.taken("a.b"), .opened("a.b")] {
            #expect(HandOver.message(seen, .picture, app: { $0 }) == nil && HandOver.message(seen, one, app: { $0 }) == nil)
        }
        #expect(HandOver.message(.refused("com.x"), one, app: { _ in "Chrome" })?.title == "Chrome doesn't take this kind of file")
        // A file is never lost without a word about where it is.
        for outcome in [HandOver.Outcome.refused("a.b"), .failed("a.b"), .otherProfile("a.b"), .noApp, .phoneAppTooOld, nil] {
            #expect(HandOver.message(outcome, one, app: { $0 })?.detail.contains("Download/Conduit") == true)
            #expect(HandOver.message(outcome, .picture, app: { $0 })?.detail.contains("Download/Conduit") == false)
        }
    }

    @Test func theWindowUnderADrop() throws {
        func task(_ id: Int, _ rect: (Int, Int, Int, Int), z: Int, visible: Bool = true, type: TaskActivityType? = nil) throws -> PhoneTask {
            PhoneTask(taskId: id, rootTaskId: id, displayId: 2, component: "a.b\(id)/.C",
                      bounds: try #require(PixelRect(left: rect.0, top: rect.1, right: rect.2, bottom: rect.3)),
                      isVisible: visible, zOrder: z, windowingMode: nil, rootActivityType: type)
        }
        let windows = [try task(1, (0, 0, 1000, 1000), z: 9, type: .home), try task(2, (100, 100, 600, 600), z: 2),
                       try task(3, (300, 300, 900, 900), z: 1), try task(4, (0, 0, 1000, 1000), z: 0, visible: false)]
        func under(_ x: Double, _ y: Double) -> Int? {
            HandOver.target(of: DroppedFile(path: "/a", x: x, y: y), windows: windows, width: 1000, height: 1000)?.taskId
        }
        #expect(under(0.4, 0.4) == 3, "the upper one")
        #expect(under(0.2, 0.2) == 2)
        #expect(under(0.05, 0.05) == nil, "the desktop")
        #expect(HandOver.target(of: DroppedFile(path: "/a"), windows: windows, width: 1000, height: 1000) == nil)
    }

    @Test func kindsOfFiles() {
        #expect(HandOver.isPicture("Screenshot 2026-12-28 at 10.00.PNG") && HandOver.isPicture("a.heic") && !HandOver.isPicture("a.pdf"))
        #expect(HandOver.isPicturePath("/Users/me/fun.gif") && !HandOver.isPicture("fun.gif") && !HandOver.isPicturePath("/Users/me/notes.txt"))
        #expect(HandOver.isApp("x.APK") && !HandOver.isApp("apk"))
    }

    // MARK: What is pasted (a clipboard of its own, never the user's)

    private func pasted(_ fill: (NSPasteboard) -> Void) -> HandOverSource? {
        let own = NSPasteboard.withUniqueName()
        defer { own.releaseGlobally() }
        own.clearContents()
        fill(own)
        return HandOverSource(own)
    }

    @Test func whatAPasteBrings() {
        let file = URL(fileURLWithPath: "/tmp/a b.pdf"), picture = Data([1, 2, 3])
        #expect(pasted { $0.writeObjects([file as NSURL]) } == .files([file]))
        #expect(pasted { $0.setString("/Users/x/Documents/Screenshot 1.png", forType: .string) }
            == .files([URL(fileURLWithPath: "/Users/x/Documents/Screenshot 1.png")]))
        #expect(pasted { $0.setData(picture, forType: .png) } == .picture(picture))
        #expect(pasted { $0.setData(picture, forType: .tiff) } == .picture(picture))
        #expect(pasted { $0.setString("hello", forType: .string) } == nil)
        #expect(pasted { $0.setString("hello", forType: .string); $0.setData(picture, forType: .png) } == nil, "text with a picture of itself")
        #expect(pasted { $0.setString("/a.png\n/b.png", forType: .string) } == nil)
        #expect(pasted { $0.writeObjects([URL(string: "https://example.org/a.png")! as NSURL]) } == nil, "a link is no file")
        #expect(pasted { _ in } == nil)
    }

    @Test func aFreshScreenshotCountsUntilSomethingIsCopied() {
        let taken = Date(timeIntervalSince1970: 1000)
        let shot = FreshScreenshot(file: URL(fileURLWithPath: "/a.png"), taken: taken, changeCount: 7)
        #expect(shot.counts(changeCount: 7, now: taken) && shot.counts(changeCount: 7, now: taken + 119))
        #expect(!shot.counts(changeCount: 8, now: taken + 1), "something else was copied since")
        #expect(!shot.counts(changeCount: 7, now: taken + 120) && !shot.counts(changeCount: 7, now: taken - 1))
    }

    /// Noise can't be compressed, so its size is known.
    private func picture(_ side: Int, as type: UTType) throws -> Data {
        var seed: UInt64 = 1
        let bytes = (0..<side * side * 4).map { _ -> UInt8 in
            seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return UInt8(truncatingIfNeeded: seed >> 33)
        }
        let provider = try #require(CGDataProvider(data: Data(bytes) as CFData))
        let image = try #require(CGImage(width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4,
                                         space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: .init(rawValue: CGImageAlphaInfo.noneSkipLast.rawValue),
                                         provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent))
        let out = NSMutableData()
        let destination = try #require(CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        try #require(CGImageDestinationFinalize(destination))
        return out as Data
    }

    @Test func picturesForThePhone() throws {
        let png = try picture(40, as: .png), jpeg = try picture(40, as: .jpeg)
        #expect(PhonePicture.make(from: png)?.bytes == png && PhonePicture.make(from: png)?.mime == "image/png", "untouched")
        #expect(PhonePicture.make(from: jpeg)?.bytes == jpeg && PhonePicture.make(from: jpeg)?.mime == "image/jpeg")
        #expect(PhonePicture.make(from: try picture(40, as: .tiff))?.mime == "image/png", "a screenshot stays exact")
        if let heic = try? picture(64, as: .heic) { #expect(PhonePicture.make(from: heic)?.mime == "image/jpeg") }
        #expect(PhonePicture.make(from: Data("no picture".utf8)) == nil)
    }

    @Test func aLargePictureIsMadeSmaller() throws {
        let png = try picture(700, as: .png)
        let limit = png.count / 2
        let made = try #require(PhonePicture.make(from: png, limit: limit))
        #expect(made.mime == "image/jpeg" && made.bytes.count <= limit)
        #expect(PhonePicture.make(from: png, limit: 100) == nil, "never more than the phone takes")
    }
}
