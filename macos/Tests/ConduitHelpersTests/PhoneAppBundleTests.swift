import CoreGraphics
import Foundation
import ImageIO
import Testing
@testable import ConduitHelpers

@Suite("Phone apps among the Mac's apps")
struct PhoneAppBundleTests {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("conduit-phone-apps-\(UUID().uuidString)", isDirectory: true)
    let chat = PhoneAppBundle.Note(package: "org.example.chat_app", label: "Chat")

    @Test("a name from the phone can't leave the folder, hide the file or break a line", arguments: [
        ("Chat", "Chat"), ("../../evil", "-..-evil"), ("a/b:c", "a-b-c"), (".hidden", "hidden"), ("  Two\nlines\u{0} ", "Two lines"),
        ("\u{202E}gpj.exe", "gpj.exe"), ("", "chat_app"), ("...", "chat_app"), ("天気 ☀️", "天気 ☀️"),
        ("می\u{200C}خواهم", "می\u{200C}خواهم"), ("क्\u{200D}ष", "क्\u{200D}ष"), ("👨\u{200D}👩\u{200D}👧 Family", "👨\u{200D}👩\u{200D}👧 Family"), ("\u{200D}", "chat_app"),
    ])
    func names(label: String, expected: String) {
        #expect(PhoneAppBundle.fileName(label: label, package: chat.package) == expected)
    }

    @Test("a very long name still fits a file name")
    func longName() {
        let name = PhoneAppBundle.fileName(label: String(repeating: "語", count: 300), package: chat.package)
        #expect(name.utf8.count <= 120 && !name.isEmpty)
    }

    @Test("two packages never share an id")
    func ids() {
        #expect(PhoneAppBundle.bundleId("a.b_c") == "com.conduit.mac.phone.a.b-c")
        #expect(PhoneAppBundle.bundleId("a.b_c") != PhoneAppBundle.bundleId("a.bc"))
    }

    @Test("made, found again, and removed without a trace")
    func roundTrip() throws {
        let place = try PhoneAppBundle.write(chat, icns: Data([1]), conduit: "/Applications/Conduit.app", into: folder)
        #expect(place.lastPathComponent == "Chat.app")
        #expect(PhoneAppBundle.all(in: folder).keys.sorted() == [chat.package])
        #expect(Bundle(url: place)?.bundleIdentifier == "com.conduit.mac.phone.org.example.chat-app")
        #expect(FileManager.default.isExecutableFile(atPath: place.path + "/Contents/MacOS/open"))
        #expect(PhoneAppBundle.opened(by: place.appendingPathComponent("Contents/Resources/phone.conduitapp")) == chat)
        try PhoneAppBundle.remove(place, package: chat.package)
        PhoneAppBundle.tidy(folder)
        #expect(!FileManager.default.fileExists(atPath: folder.path))
    }

    @Test("the same app again takes its old place; another app of that name gets a number")
    func places() throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        let first = try PhoneAppBundle.write(chat, icns: nil, conduit: "/c", into: folder)
        #expect(try PhoneAppBundle.write(chat, icns: nil, conduit: "/c", into: folder).path == first.path)
        let other = try PhoneAppBundle.write(.init(package: "org.other.chat", label: "Chat"), icns: nil, conduit: "/c", into: folder)
        #expect(other.lastPathComponent == "Chat 2.app")
        let renamed = try PhoneAppBundle.write(.init(package: chat.package, label: "Chat+"), icns: nil, conduit: "/c", into: folder)
        #expect(renamed.lastPathComponent == "Chat+.app")
        #expect(PhoneAppBundle.all(in: folder).count == 2)
    }

    @Test("what Conduit did not make is neither listed, opened nor removed")
    func strangers() throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        let mine = try PhoneAppBundle.write(chat, icns: nil, conduit: "/c", into: folder)
        let theirs = folder.appendingPathComponent("Theirs.app/Contents/Resources", isDirectory: true)
        try FileManager.default.createDirectory(at: theirs, withIntermediateDirectories: true)
        let bundle = folder.appendingPathComponent("Theirs.app")
        #expect(PhoneAppBundle.all(in: folder).count == 1)
        try PhoneAppBundle.remove(bundle, package: chat.package)
        try PhoneAppBundle.remove(mine, package: "org.other.app")
        #expect(FileManager.default.fileExists(atPath: bundle.path) && FileManager.default.fileExists(atPath: mine.path))

        let note = theirs.appendingPathComponent("phone.conduitapp")
        for text in ["", "{}", #"{"package":"com.a;reboot","label":"x"}"#, #"{"package":"a","label":"x"}"#, String(repeating: " ", count: 5000)] {
            try Data(text.utf8).write(to: note)
            #expect(PhoneAppBundle.read(bundle) == nil)
        }
        // The right file in the wrong place, a web address, and something else.
        let loose = folder.appendingPathComponent("phone.conduitapp")
        try JSONEncoder().encode(chat).write(to: loose)
        #expect(PhoneAppBundle.opened(by: loose) == nil)
        #expect(PhoneAppBundle.opened(by: URL(string: "https://example.org/Chat.app/Contents/Resources/phone.conduitapp")!) == nil)
        #expect(PhoneAppBundle.opened(by: mine.appendingPathComponent("Contents/Info.plist")) == nil)
    }

    @Test("after Conduit moved, the app finds it again")
    func movedConduit() throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        let place = try PhoneAppBundle.write(chat, icns: nil, conduit: "/old/Conduit.app", into: folder)
        try PhoneAppBundle.refresh(place, conduit: "/new/Conduit.app")
        #expect(try String(contentsOf: place.appendingPathComponent("Contents/Resources/conduit-path"), encoding: .utf8) == "/new/Conduit.app")
        #expect(PhoneAppBundle.read(place) == chat)
    }

    // MARK: Icon

    private func picture(_ side: Int = 96, _ paint: (CGContext, CGRect) -> Void) -> CGImage {
        let c = CGContext(data: nil, width: side, height: side, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        paint(c, CGRect(x: 0, y: 0, width: side, height: side))
        return c.makeImage()!
    }

    @Test("one colour behind the picture fills the tile, whatever shape the phone cut")
    func plainIcon() throws {
        for circle in [true, false] {
            let icon = picture { c, r in
                c.setFillColor(CGColor(srgbRed: 0, green: 0.5, blue: 1, alpha: 1))
                if circle { c.fillEllipse(in: r) } else { c.addPath(CGPath(roundedRect: r, cornerWidth: 26, cornerHeight: 26, transform: nil)); c.fillPath() }
                c.setFillColor(CGColor(srgbRed: 1, green: 1, blue: 1, alpha: 1))
                c.fillEllipse(in: r.insetBy(dx: 30, dy: 30))
            }
            let (look, box) = try #require(PhoneAppIconTile.look(of: icon))
            guard case .plain(let red, let green, let blue) = look else { Issue.record("\(look)"); continue }
            #expect(red < 4 && abs(green - 128) < 4 && blue > 251)
            #expect(box.width > 92)
        }
    }

    @Test("a colour that changes goes to the edge, and a loose shape gets a white tile")
    func otherIcons() throws {
        let blend = picture { c, r in
            c.addEllipse(in: r)
            c.clip()
            let g = CGGradient(colorsSpace: nil, colors: [CGColor(srgbRed: 1, green: 0, blue: 0.5, alpha: 1), CGColor(srgbRed: 1, green: 0.8, blue: 0, alpha: 1)] as CFArray, locations: nil)!
            c.drawLinearGradient(g, start: .zero, end: CGPoint(x: 96, y: 96), options: [])
        }
        #expect(PhoneAppIconTile.look(of: blend)?.0 == .full)
        let triangle = picture { c, _ in
            c.setFillColor(CGColor(srgbRed: 0, green: 0.6, blue: 0, alpha: 1))
            c.addLines(between: [CGPoint(x: 10, y: 10), CGPoint(x: 86, y: 10), CGPoint(x: 48, y: 86)])
            c.fillPath()
        }
        #expect(PhoneAppIconTile.look(of: triangle)?.0 == .loose)
        #expect(PhoneAppIconTile.look(of: picture { _, _ in }) == nil)
    }

    @Test("the icon file has every size up to 1024")
    func icns() throws {
        let icon = picture { c, r in c.setFillColor(CGColor(srgbRed: 1, green: 0, blue: 0, alpha: 1)); c.fillEllipse(in: r) }
        let data = try #require(PhoneAppIconTile.icns(icon))
        let file = try #require(CGImageSourceCreateWithData(data as CFData, nil))
        let sides = Set((0..<CGImageSourceGetCount(file)).compactMap { CGImageSourceCreateImageAtIndex(file, $0, nil)?.width })
        #expect(sides.isSuperset(of: [16, 32, 64, 128, 256, 512, 1024]))
    }
}
