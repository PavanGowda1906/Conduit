/// Settings › This Mac: what Conduit needs from this Mac, what is missing and what to do about it. Built from
/// answers macOS gives without asking the user anything.
public struct MacHealth: Equatable, Sendable {
    public enum Kind: String, CaseIterable, Sendable { case adb, scrcpy, localNetwork, accessibility, screenRecording, openAtLogin }
    public enum State: Equatable, Sendable {
        case ready, missing
        /// Off, and nothing the user switched on needs it.
        case notNeeded
        /// macOS does not say.
        case unknown
    }

    public struct Item: Equatable, Identifiable, Sendable {
        public let kind: Kind
        public let title: String
        public let detail: String
        public let state: State
        /// The button; nil: nothing to press.
        public let fix: String?
        public var id: String { kind.rawValue }
    }

    public struct Facts: Equatable, Sendable {
        public var adbPath: String?
        public var scrcpyPath: String?
        /// macOS refused a connection to the local network.
        public var localNetworkRefused = false
        /// The phone is connected over the network right now, so it is certainly allowed.
        public var localNetworkUsed = false
        /// The user lets a phone control this Mac: only that needs the next two.
        public var remoteControlAllowed = false
        public var accessibility = false
        public var screenRecording = false
        public var opensAtLogin = false
        public var loginNeedsApproval = false

        public init() {}
    }

    public let items: [Item]

    public init(_ f: Facts) {
        func forControl(_ kind: Kind, _ title: String, _ granted: Bool, _ use: String) -> Item {
            Item(kind: kind, title: title,
                 detail: granted ? "Allowed: \(use)" : f.remoteControlAllowed
                     ? "Off. Switch Conduit on in System Settings, to \(use)" : "Only needed to \(use)",
                 state: granted ? .ready : f.remoteControlAllowed ? .missing : .notNeeded,
                 fix: !granted && f.remoteControlAllowed ? "Allow…" : nil)
        }
        items = [
            Item(kind: .adb, title: "adb", detail: f.adbPath
                    ?? "Not found. The cable, app windows and PC Mode need it: brew install android-platform-tools",
                 state: f.adbPath == nil ? .missing : .ready, fix: nil),
            Item(kind: .scrcpy, title: "scrcpy", detail: f.scrcpyPath
                    ?? "Not found. Mirroring, app windows and the camera need it: brew install scrcpy",
                 state: f.scrcpyPath == nil ? .missing : .ready, fix: nil),
            Item(kind: .localNetwork, title: "Local Network", detail: f.localNetworkRefused
                    ? "macOS refuses Conduit's connections. Switch Conduit on under Privacy & Security › Local Network"
                    : f.localNetworkUsed ? "Allowed: the phone is connected over it"
                    : "No problem seen. macOS only tells once Conduit connects over Wi-Fi",
                 state: f.localNetworkRefused ? .missing : f.localNetworkUsed ? .ready : .unknown,
                 fix: f.localNetworkRefused ? "Open Settings" : nil),
            forControl(.accessibility, "Accessibility", f.accessibility, "move the pointer and type from the phone"),
            forControl(.screenRecording, "Screen Recording", f.screenRecording, "show this Mac's screen on the phone"),
            Item(kind: .openAtLogin, title: "Open at Login", detail: f.loginNeedsApproval
                    ? "Waiting for you: allow Conduit under General › Login Items"
                    : f.opensAtLogin ? "On: Conduit reconnects by itself after a restart" : "Off: open Conduit yourself after a restart",
                 state: f.loginNeedsApproval ? .missing : f.opensAtLogin ? .ready : .notNeeded,
                 fix: f.loginNeedsApproval ? "Open Settings" : nil),
        ]
    }

    public var missing: [Item] { items.filter { $0.state == .missing } }

    public var summary: String {
        switch missing.count {
        case 0: return "This Mac is ready"
        case 1: return "\(missing[0].title) needs attention"
        default: return "\(missing.count) things need attention"
        }
    }
}
