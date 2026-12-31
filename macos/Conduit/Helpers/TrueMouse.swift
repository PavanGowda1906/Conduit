import Foundation

/// The commands of the helpers on the phone, the same file as in the Linux app
/// (`linux/crates/conduit-mirror/helper`; there `conduit-adb/src/mouse_helper.rs`). It gives one display true
/// mouse events, or a window's screen what "Continue here" needs, runs as the adb shell for as long as this Mac holds the other end of its input, and removes
/// its own file when it ends.
public struct TrueMouseCommand: Equatable, Sendable {
    /// What the bundled client is told in its environment, also found in its binary to tell one that knows it
    /// (`scripts/scrcpy-true-mouse.patch`): the pipe to write to.
    public static let variable = "CONDUIT_TRUE_MOUSE"
    /// Its first line, once it can work.
    public static let ready = "ready"

    public enum Program: String, Sendable {
        case mouse = "Main"
        /// Gives a window's screen the touch panel of the phone's own (`ScreenTwin`).
        case twin = "Twin"
    }

    /// Eight hexadecimal digits, one per window.
    public let id: String
    /// 0: the phone's own screen.
    public let display: Int
    public let program: Program

    public init?(id: UInt32, display: Int, program: Program = .mouse) {
        guard display >= 0 else { return nil }
        let hex = String(id & 0x7fff_ffff, radix: 16)
        self.id = String(repeating: "0", count: 8 - hex.count) + hex
        self.display = display
        self.program = program
    }

    public var file: String { "/data/local/tmp/conduit-mouse-\(id).jar" }
    public var checksum: [String] { ["sha256sum", file] }
    public var run: [String] {
        // `nohup`: the twin has to outlive a cable that is pulled, until its screen is gone.
        ["CLASSPATH=\(file)"] + (program == .twin ? ["nohup"] : []) + ["app_process", "/", "io.conduit.mouse.\(program.rawValue)", "scid=\(id)", "display=\(display)"]
            + (display == 0 ? ["phone"] : [])
    }
    /// For one that did not leave by itself. The brackets keep `pkill` from finding its own shell.
    public var clean: String { "rm -f \(file); pkill -f 'conduit[.]mouse.\(program.rawValue) scid=\(id)'" }

    /// Whether what `checksum` printed is this file's.
    public static func matches(_ output: String, sha256: String) -> Bool {
        sha256.count == 64 && output.split(whereSeparator: \.isWhitespace).first.map(String.init) == sha256
    }
}
