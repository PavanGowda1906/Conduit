import Foundation

/// How big the page is that a scrcpy window shows, so that it moves as far as two fingers on the trackpad do
/// (`scripts/scrcpy-trackpad.patch`): its short side in dp and in the phone's own pixels.
public enum TrackpadPage {
    /// Names the file the client reads at the start of each scroll. Also found in the client binary.
    public static let variable = "CONDUIT_PAGE_DP"

    /// For the phone's own screen, after `-s <serial>`. A display made for a window tells its size by itself.
    public static let ask = ["shell", "wm size; wm density"]

    /// Nil for an answer that is none; the client then takes a usual phone.
    public static func text(answer: String) -> String? {
        guard let size = PhoneDisplaySize.parse(wmSize: answer) else { return nil }
        var dpi: Int?
        for line in answer.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: ":").map { $0.trimmingCharacters(in: .whitespaces) }
            guard parts.count == 2, let value = Int(parts[1]) else { continue }
            // What the user set counts, whichever comes first.
            if parts[0] == "Override density" { dpi = value } else if parts[0] == "Physical density", dpi == nil { dpi = value }
        }
        return dpi.flatMap { text(width: size.width, height: size.height, dpi: $0) }
    }

    public static func text(width: Int, height: Int, dpi: Int) -> String? {
        let side = min(width, height)
        guard side > 0, (40...2000).contains(dpi) else { return nil }
        return "\(Int((Double(side) * 160 / Double(dpi)).rounded())) \(side)\n"
    }
}
