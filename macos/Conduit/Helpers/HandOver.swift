import Foundation

// Files and pictures from this Mac for the app that is open in the Mirror, PC Mode or an app window. The scrcpy client
// reports ⌘V and drops (`scripts/scrcpy-hand-over.patch`), Conduit brings the file to the phone, and one command there
// has the open app take it: a picture by the phone's own Paste, everything else, and a picture the app did not take,
// on the app's own "send to" page (`GiveActivity` in the phone app). `hand_over.rs` in the Linux app does the same.

/// A file dropped on a window.
public struct DroppedFile: Equatable, Sendable {
    public let path: String
    /// Where on the phone's picture, 0...1; nil when it is not known.
    public let x: Double?
    public let y: Double?

    public init(path: String, x: Double? = nil, y: Double? = nil) {
        self.path = path
        self.x = x
        self.y = y
    }

    /// `Conduit: drop 5000 2500 /Users/a/My%20file.pdf`
    static func parse(line: String) -> DroppedFile? {
        let prefix = "Conduit: drop "
        guard line.hasPrefix(prefix) else { return nil }
        let parts = line.dropFirst(prefix.count).split(separator: " ", maxSplits: 2, omittingEmptySubsequences: false)
        guard parts.count == 3, let x = Int(parts[0]), let y = Int(parts[1]),
              let path = String(parts[2]).removingPercentEncoding, path.hasPrefix("/") else { return nil }
        let inside = (0...10_000).contains(x) && (0...10_000).contains(y)
        return DroppedFile(path: path, x: inside ? Double(x) / 10_000 : nil, y: inside ? Double(y) / 10_000 : nil)
    }
}

public enum HandOver {
    /// Named in the client's environment: a file whose first byte is `mark` when a paste is for Conduit whatever the
    /// clipboard holds. Also found in the client binary, to tell a client that reports drops and pastes.
    public static let variable = "CONDUIT_HAND_OVER"
    public static let mark = UInt8(ascii: "P")

    public static let maxFiles = 50
    /// The most the phone takes on its clipboard.
    public static let maxPictureBytes = 8 * 1024 * 1024
    /// Where files go on the phone. The phone app hands out nothing else.
    public static let folder = "/Download/Conduit/"

    public enum Item: Equatable, Sendable {
        /// The picture that was just put on the phone's clipboard.
        case picture
        /// Phone paths below `folder`.
        case files([String])
    }

    /// What became of it, with the app it was for.
    public enum Outcome: Equatable, Sendable {
        /// The open app took the picture.
        case taken(String)
        /// The app asks on its own page whom to send it to.
        case opened(String)
        /// The app has no such page.
        case refused(String)
        case failed(String)
        /// A second copy of the app, or one in a work profile: Conduit reaches only the user's own.
        case otherProfile(String)
        /// The home screen, the lock screen or the shade is in front.
        case noApp
        case phoneAppTooOld

        /// The last line of `PhoneShellCommand.handOver`.
        public static func parse(_ output: String) -> Outcome? {
            guard let line = output.split(whereSeparator: \.isNewline).last else { return nil }
            let words = line.split(separator: " ")
            guard let first = words.first else { return nil }
            if first == "NOAPP" { return .noApp }
            if first == "OLD" { return .phoneAppTooOld }
            guard words.count == 2 else { return nil }
            let app = String(words[1])
            switch first {
            case "TOOK": return .taken(app)
            case "OPENED": return .opened(app)
            case "NONE": return .refused(app)
            case "FAILED", "LATE": return .failed(app)
            case "OTHER": return .otherProfile(app)
            default: return nil
            }
        }
    }

    public struct Message: Equatable, Sendable {
        public let icon: String
        public let title: String
        public let detail: String

        public init(icon: String, title: String, detail: String) {
            self.icon = icon
            self.title = title
            self.detail = detail
        }
    }

    /// What to say about it; nil when the phone's own screen shows it. `app` gives an app's name.
    public static func message(_ outcome: Outcome?, _ item: Item, app: (String) -> String) -> Message? {
        let saved: String?
        if case .files(let paths) = item {
            saved = paths.count == 1 ? "The file is on the phone, in Download/Conduit." : "The files are on the phone, in Download/Conduit."
        } else {
            saved = nil
        }
        let copied = "The picture is on the phone's clipboard."
        switch outcome {
        case .taken, .opened:
            return nil
        case .refused(let name):
            return saved.map { Message(icon: "folder", title: "\(app(name)) doesn't take this kind of file", detail: $0) }
                ?? Message(icon: "image", title: "\(app(name)) didn't take the picture", detail: copied + " Hold a text field there and choose Paste.")
        case .otherProfile(let name):
            return Message(icon: "folder", title: "Conduit can't hand it to this copy of \(app(name))",
                           detail: (saved ?? copied) + " Only the phone's first copy of an app can be reached.")
        case .noApp:
            return saved.map { Message(icon: "folder", title: "Saved on the phone", detail: $0 + " Open an app first to send it from there.") }
                ?? Message(icon: "image", title: "No app is open on the phone", detail: copied + " Open a chat or a note there, then try again.")
        case .phoneAppTooOld:
            return Message(icon: "download", title: "Update Conduit on the phone", detail: (saved ?? copied) + " This version can't pass it on to an app.")
        case .failed, nil:
            return Message(icon: "error", title: "The phone didn't pass it on", detail: saved ?? copied)
        }
    }

    /// The window under a drop: the topmost one there. `windows` may come in any order.
    public static func target(of drop: DroppedFile, windows: [PhoneTask], width: Int, height: Int) -> PhoneTask? {
        guard let x = drop.x, let y = drop.y else { return nil }
        let px = Int(x * Double(width)), py = Int(y * Double(height))
        return windows.filter { $0.isVisible && $0.rootActivityType != .home }
            .sorted { $0.zOrder < $1.zOrder }
            .first { (($0.bounds.left)..<($0.bounds.left + $0.bounds.width)).contains(px)
                && (($0.bounds.top)..<($0.bounds.top + $0.bounds.height)).contains(py) }
    }

    /// Picture files that are pasted as a picture rather than sent as a file.
    public static func isPicture(_ name: String) -> Bool {
        ["png", "jpg", "jpeg", "heic", "heif", "webp", "tif", "tiff"].contains((name as NSString).pathExtension.lowercased())
    }

    /// A copied path the phone's window does not type but reports (`sc_is_picture_path` in the scrcpy patch).
    public static func isPicturePath(_ path: String) -> Bool { isPicture(path) || (path as NSString).pathExtension.lowercased() == "gif" }

    public static func isApp(_ name: String) -> Bool { (name as NSString).pathExtension.lowercased() == "apk" }
}

extension PhoneShellCommand {
    /// Has the app in front on `display` take `item`, and prints one line for `HandOver.Outcome`. `app`: the one that
    /// was meant; when another is in front, only that one's "send to" page is opened. `id` tells the answers of
    /// two requests apart. File names go as Base64: none of them ever meets the phone's shell.
    public static func handOver(_ item: HandOver.Item, to app: String? = nil, display: Int, id: String) throws -> [String] {
        guard displayIdRange.contains(display) else { throw Failure.invalidArgument("display") }
        guard !id.isEmpty, id.utf8.count <= 40, id.utf8.allSatisfy({ $0.isLetterOrDigit || $0 == UInt8(ascii: "-") }) else {
            throw Failure.invalidArgument("id")
        }
        if let app, !AndroidName.isValidPackage(app) { throw Failure.invalidArgument("package") }
        var what = "picture"
        if case .files(let paths) = item {
            guard (1...HandOver.maxFiles).contains(paths.count),
                  paths.allSatisfy({ $0.hasPrefix(HandOver.folder) && !$0.contains("\0") }) else { throw Failure.invalidArgument("path") }
            what = paths.map { path in
                Data(path.utf8).base64EncodedString().replacingOccurrences(of: "+", with: "-")
                    .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
            }.joined(separator: ",")
        }
        return ["set", "--", "\(display)", app ?? "-", id, what, ";", handOverScript]
    }

    /// `$1` display, `$2` app or `-`, `$3` id, `$4` `picture` or the files. The same as in `hand_over.rs`.
    static let handOverScript =
        "D=$1; T=$2; I=$3; L=$4; X=; S=; [ $D = 0 ] || S=\"--display $D\"; "
        + "W=displays; K=\"-d $D\"; [ \"$(getprop ro.build.version.sdk)\" -ge 29 ] || { W=windows; K=; }; "
        // The user and the package of the app in front on that display, also while its window is only just opening
        // or shows a menu. None when the lock screen or the shade has the focus: their windows name no app.
        + "set -- $(dumpsys window $W </dev/null 2>/dev/null | grep -E '^ *Display: mDisplayId=|mCurrentFocus=|mFocusedApp=' | "
        + "{ d=; [ $D = 0 ] && d=1; f=; a=; while read -r l; do case \"$l\" in (\"Display: mDisplayId=$D\"|\"Display: mDisplayId=$D \"*) d=1;; "
        + "(\"Display: \"*) d=;; (mCurrentFocus=*) [ \"$d\" ] && f=$l;; (mFocusedApp=*) [ \"$d\" ] && a=$l;; esac; done; "
        + "case \"$f\" in (*/*|*Popup*|*=null*|'') f=$a;; esac; u=; for w in $f; do w=${w%%\\}*}; case $w in (u[0-9]*) u=$w;; "
        + "(*/*) echo \"$u ${w%%/*}\"; break;; esac; done; }); U=$1; P=$2; "
        + "[ $T = - ] || { [ \"$P\" = $T ] || { U=u0; X=1; }; P=$T; }; "
        // Conduit's own window there is PC Mode's desktop; its "send to" page would send the file back.
        + "case \"$P\" in (''|com.conduit.companion) echo NOAPP; exit 0;; esac; "
        // The phone's own Paste. The phone app sees whether this app then opened the picture.
        + "if [ $L = picture ]; then L=; if [ -z \"$X\" ]; then read -r n r </proc/uptime; input $K keyevent 279; "
        + "case \"$(content query --uri \"content://com.conduit.companion.state/pasted?by=$P&since=${n%.*}${n#*.}0\" 2>/dev/null)\" in "
        + "(*pasted=yes*) echo \"TOOK $P\"; exit 0;; (*pasted=no*) ;; (*) echo OLD; exit 0;; esac; fi; else L=\"--esa paths $L\"; fi; "
        + "[ \"$U\" = u0 ] || [ \"$U\" = \"u$(am get-current-user)\" ] || { echo \"OTHER $P\"; exit 0; }; "
        + "am start $S -n com.conduit.companion/.GiveActivity --es id $I --es to $P $L >/dev/null 2>&1; "
        + "case \"$(content query --uri \"content://com.conduit.companion.state/given?id=$I\" 2>/dev/null)\" in (*given=opened*) echo \"OPENED $P\";; "
        // A home screen has no such page: no app is open then.
        + "(*given=none*) case \"$(cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.HOME 2>/dev/null)\" in "
        + "(*\"$P/\"*) echo NOAPP;; (*) echo \"NONE $P\";; esac;; (*given=*) echo \"FAILED $P\";; (*) echo OLD;; esac; exit 0"

    /// Longer than everything `handOver` waits for on a slow phone.
    public static let handOverTimeout: TimeInterval = 15
}

private extension UInt8 {
    var isLetterOrDigit: Bool {
        (UInt8(ascii: "a")...UInt8(ascii: "z")).contains(self) || (UInt8(ascii: "A")...UInt8(ascii: "Z")).contains(self)
            || (UInt8(ascii: "0")...UInt8(ascii: "9")).contains(self)
    }
}
