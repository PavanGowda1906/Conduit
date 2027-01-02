/// The phone has an older Conduit than this Mac: what Home says about it, and what its button does. Every Conduit for
/// the Mac brings the phone app of the same release, so nobody has to look for it (`PhoneAppUpdateController`).
public enum PhoneAppUpdate: Equatable, Sendable {
    /// Nothing to say: the phone has the same one or a newer one, or one of them is no release.
    case none
    case offer
    case updating
    case failed(String)
    /// The app there was signed with another key, and Android lets no other app take its place. True of every release up
    /// to 2026.12.27 and of every build made at home.
    case otherKey
    /// Takes the old app off, puts the new one on and pairs it.
    case replacing
    case replaceFailed(String)

    public enum Action: Equatable, Sendable { case update, replace }

    public struct Line: Equatable, Sendable {
        public let text: String
        public var button: String?
        public var action: Action?
        public var isBusy = false
    }

    public var isBusy: Bool { self == .updating || self == .replacing }

    /// Releases are named after their day, `2026.12.27`, a second one of that day `2026.12.27.2`. Any other name says
    /// nothing about what is older.
    public static func isOlder(_ phone: String, than computer: String) -> Bool {
        guard let phone = release(phone), let computer = release(computer) else { return false }
        return phone.lexicographicallyPrecedes(computer)
    }

    private static func release(_ name: String) -> [Int]? {
        let parts = name.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3 || parts.count == 4, parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              parts.allSatisfy({ !$0.isEmpty && $0.count <= 4 && $0.allSatisfy { $0.isASCII && $0.isNumber } }) else { return nil }
        return parts.compactMap { Int($0) } + (parts.count == 3 ? [1] : [])
    }

    /// `canReach`: adb gets to the phone, over the cable or through Screen over Wi-Fi. Replacing takes the cable: the
    /// way over Wi-Fi goes through the very app that is taken off.
    public func line(canReach: Bool, onCable: Bool) -> Line? {
        switch self {
        case .none: return nil
        case .offer:
            let what = "Conduit on the phone is older than on this Mac, so some things don't work yet."
            return canReach ? Line(text: what, button: "Update", action: .update) : Line(text: what + " Plug the phone in to update it.")
        case .updating: return Line(text: "Updating Conduit on the phone. The connection drops for a moment…", isBusy: true)
        case .failed(let why): return Line(text: why, button: canReach ? "Try again" : nil, action: canReach ? .update : nil)
        case .otherKey:
            let what = "Android can't update this older Conduit, only replace it. That is needed just this once. What you changed in "
                + "the phone's Conduit app goes back to its start, and other computers have to be paired again."
            return onCable ? Line(text: what, button: "Replace", action: .replace) : Line(text: what + " Plug the phone in for it.")
        case .replacing: return Line(text: "Replacing Conduit on the phone. Leave the cable in…", isBusy: true)
        // Without the old app the phone no longer counts as plugged in, so this one always has its button.
        case .replaceFailed(let why): return Line(text: why, button: "Try again", action: .replace)
        }
    }

    /// What adb's answer to the install means. Nil: the new app is on the phone, and it only has to come back.
    /// `overWifi`: adb's own way went through the old app, which ends in the middle of its answer.
    public static func afterInstall(output: String?, succeeded: Bool, timedOut: Bool, overWifi: Bool) -> PhoneAppUpdate? {
        guard let output, !timedOut else { return .failed("The phone did not answer in time. Look at its screen, then try again.") }
        if output.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") { return .otherKey }
        if let why = FirstSteps.installProblem(output) { return .failed(why) }
        return succeeded || overWifi ? nil : .failed("The phone went away. Check the cable, then try again.")
    }

    public static let hasNotComeBack = "The new Conduit is on the phone, but it hasn't connected yet. Open it on the phone once."
}
