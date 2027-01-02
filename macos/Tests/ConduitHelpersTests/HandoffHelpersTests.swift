import Foundation
import Testing
@testable import ConduitHelpers

struct HandoffHelpersTests {
    @Test func urlPolicyAllowsOnlyHttpAndHttps() {
        for ok in ["http://a.b", "https://example.com/x?y=1#z", "HTTPS://EXAMPLE.COM", "http://10.0.0.1:8080/p", "  https://example.com  "] {
            #expect(HandoffUrlPolicy.validated(ok) != nil, "\(ok)")
        }
        for bad in [
            "", "javascript:alert(1)", "file:///etc/passwd", "intent://x#Intent;end", "content://media/1",
            "ftp://example.com", "data:text/html,hi", "https://", "http:///path", "https://exa mple.com",
            "https://exa\nmple.com/", "//example.com", "example.com", "x-apple.systempreferences:com.apple.preference.security",
            "https://example.com/\u{0}",
        ] {
            #expect(HandoffUrlPolicy.validated(bad) == nil, "\(bad)")
        }
        #expect(HandoffUrlPolicy.validated("https://a.b/" + String(repeating: "x", count: 2048)) == nil)
    }

    @Test func sanitizesFileNamesToOneSafeComponent() {
        #expect(HandoffFileNames.sanitize("../../etc/passwd") == "passwd")
        #expect(HandoffFileNames.sanitize("C:\\dir\\win.txt") == "win.txt")
        #expect(HandoffFileNames.sanitize(".hidden") == "hidden")
        #expect(HandoffFileNames.sanitize("..") == "Shared File")
        #expect(HandoffFileNames.sanitize("") == "Shared File")
        #expect(HandoffFileNames.sanitize("a\u{0}b.png") == "ab.png")
        #expect(HandoffFileNames.sanitize("/", fallback: "x") == "x")
        let long = HandoffFileNames.sanitize(String(repeating: "é", count: 400) + ".jpg")
        #expect(long.utf8.count <= HandoffFileNames.maxNameBytes && long.hasSuffix(".jpg"))
    }

    @Test func aFilesPlaceIsSaidInWords() {
        #expect(HandoffDestination.place(of: URL(fileURLWithPath: "/Users/me/Downloads/Conduit/a.png")) == "Downloads/Conduit")
        #expect(HandoffDestination.place(of: URL(fileURLWithPath: "/Users/me/Downloads/a.png")) == "Downloads")
    }

    @Test func destinationStaysInsideRootAndNeverOverwrites() {
        let root = URL(fileURLWithPath: "/Users/me/Downloads/Conduit", isDirectory: true)
        let first = HandoffDestination.unique(in: root, name: "a.png") { _ in false }
        #expect(first?.path == "/Users/me/Downloads/Conduit/a.png")

        let taken: Set<String> = ["/Users/me/Downloads/Conduit/a.png", "/Users/me/Downloads/Conduit/a (2).png"]
        let third = HandoffDestination.unique(in: root, name: "a.png") { taken.contains($0.path) }
        #expect(third?.path == "/Users/me/Downloads/Conduit/a (3).png")

        let escaped = HandoffDestination.unique(in: root, name: "../../../../etc/cron.d/evil") { _ in false }
        #expect(escaped?.path == "/Users/me/Downloads/Conduit/evil")
        #expect(HandoffDestination.unique(in: root, name: "x") { _ in true } == nil)
    }

    @Test func presentsShareSheetPayloads() {
        let link = HandoffPlanner.present(.url("https://example.com/path?q=1"))
        #expect(link?.kind == .link && link?.detail == "example.com" && link?.actions == [.open, .copy])
        #expect(HandoffPlanner.present(.url("javascript:alert(1)")) == nil)
        #expect(HandoffPlanner.present(.url("file:///etc/hosts")) == nil)

        let files = HandoffPlanner.present(.files([
            IncomingFile(name: "../IMG_1.jpg", mime: "image/jpeg", sizeBytes: 2_000_000),
            IncomingFile(name: "clip.mp4", mime: "video/mp4", sizeBytes: 3_000_000),
        ]))
        #expect(files?.kind == .files)
        #expect(files?.safeNames == ["IMG_1.jpg", "clip.mp4"])
        #expect(files?.actions == [.open, .reveal, .copy])
        #expect(files?.title == "Files from phone")

        let risky = HandoffPlanner.present(.files([IncomingFile(name: "Setup.PKG", mime: "application/octet-stream", sizeBytes: 10)]))
        #expect(risky?.actions == [.reveal, .copy])
        #expect(HandoffFileNames.isRiskyToOpen("run.command") && !HandoffFileNames.isRiskyToOpen("photo.jpg"))

        #expect(HandoffPlanner.present(.files([])) == nil)
        #expect(HandoffPlanner.present(.files([IncomingFile(name: "a", mime: "a/b", sizeBytes: HandoffPlanner.maxFileBytes + 1)])) == nil)
        #expect(HandoffPlanner.present(.text("")) == nil)
        #expect(HandoffPlanner.present(.clipboard(String(repeating: "x", count: HandoffPlanner.maxClipboardBytes + 1))) == nil)

        let clip = HandoffPlanner.present(.clipboard("hunter2"))
        #expect(clip?.kind == .clipboard)
        // The clipboard text itself is never part of what the toast shows.
        #expect(clip?.detail.contains("hunter2") == false)
    }
}

/// F-58: screenshot Save shares the handoff sanitiser; the Open denylist covers more launchers.
@Suite struct ScreenshotSaveNameTests {
    @Test func screenshotNamesAlwaysEndInAnImageExtension() {
        #expect(HandoffFileNames.screenshotName("Screenshot_2026.png", mime: "image/png") == "Screenshot_2026.png")
        #expect(HandoffFileNames.screenshotName("shot.jpeg", mime: "image/jpeg") == "shot.jpeg")
        #expect(HandoffFileNames.screenshotName("IMG_1.heic", mime: "image/jpeg") == "IMG_1.heic", "a photo keeps its kind")
        #expect(HandoffFileNames.screenshotName("IMG_1.HEIC", mime: "image/png") == "IMG_1.HEIC", "whatever the phone calls it")
        #expect(HandoffFileNames.screenshotName("evil.app", mime: "image/png") == "evil.png")
        #expect(HandoffFileNames.screenshotName("../../x.command", mime: "image/jpeg") == "x.jpg")
        #expect(HandoffFileNames.screenshotName(".hidden", mime: "image/png") == "hidden.png")
        #expect(HandoffFileNames.screenshotName("", mime: "image/png") == "Screenshot.png")
    }

    @Test func savePlansAUniqueNameInsideTheFolder() {
        let root = URL(fileURLWithPath: "/tmp/desk", isDirectory: true)
        let taken: Set<String> = ["/tmp/desk/a.png"]
        let url = HandoffDestination.unique(in: root, name: HandoffFileNames.screenshotName("a.png", mime: "image/png")) {
            taken.contains($0.path)
        }
        #expect(url?.lastPathComponent == "a (2).png")
    }

    @Test func moreLaunchersAreNeverOpenedDirectly() {
        for name in ["x.applescript", "x.html", "x.mobileconfig", "x.prefPane", "x.zsh", "x.dylib", "x.svg"] {
            #expect(HandoffFileNames.isRiskyToOpen(name), "\(name)")
        }
        #expect(!HandoffFileNames.isRiskyToOpen("photo.jpg"))
        #expect(!HandoffFileNames.isRiskyToOpen("notes.pdf"))
    }
}
