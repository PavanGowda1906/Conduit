/// One permission in Settings › Phone.
public struct PhonePermission: Equatable, Sendable, Identifiable {
    /// What the phone app reports about itself, also without adb.
    public struct Said: Equatable, Sendable {
        public let readsAlerts, alertsArrive, showsNotifications, allFiles: Bool

        public init(readsAlerts: Bool, alertsArrive: Bool, showsNotifications: Bool, allFiles: Bool) {
            self.readsAlerts = readsAlerts
            self.alertsArrive = alertsArrive
            self.showsNotifications = showsNotifications
            self.allFiles = allFiles
        }
    }

    public let grant: PhoneSetup.Grant
    public let isAllowed: Bool
    /// What it is for. While it is missing and this Mac can't allow it over adb: what to do on the phone.
    public let detail: String
    public var id: PhoneSetup.Grant { grant }

    /// The one list: `adb` is what this Mac read on the phone. Where the phone app says something itself, that counts.
    /// What is missing comes first.
    public static func list(adb: [PhoneSetup.Grant: Bool], said: Said?, sdk: Int?) -> [PhonePermission] {
        var allowed = adb
        if let said {
            allowed[.notificationAccess] = said.readsAlerts && said.alertsArrive
            // Before Android 13 and 11 there is nothing to ask for, or something else.
            if adb[.postNotifications] != nil || (sdk ?? 0) >= 33 { allowed[.postNotifications] = said.showsNotifications }
            allowed[adb[.storage] != nil || (sdk ?? 30) < 30 ? .storage : .allFilesAccess] = said.allFiles
        }
        let list = PhoneSetup.Grant.allCases.compactMap { grant in
            allowed[grant].map { ok in
                let isStuck = grant == .notificationAccess && said?.readsAlerts == true
                return PhonePermission(grant: grant, isAllowed: ok,
                                       detail: ok ? PhoneReady.feature(of: grant) : isStuck ? PhoneSetup.listenerHint
                                           : adb[grant] == nil ? grant.onPhone : PhoneReady.feature(of: grant))
            }
        }
        return list.filter { !$0.isAllowed } + list.filter(\.isAllowed)
    }

    /// "Set up everything": something is missing, and this Mac can allow it over adb.
    public static func canSetUp(_ list: [PhonePermission], reachable: Bool, missingOverAdb: Int) -> Bool {
        reachable && missingOverAdb > 0 && list.contains { !$0.isAllowed }
    }

    /// The line under "Phone permissions". It promises only what the button beside it does.
    public static func summary(_ list: [PhonePermission], reachable: Bool, canSetUp: Bool) -> String {
        if list.isEmpty { return "Connect the phone to see what it still needs." }
        if list.allSatisfy(\.isAllowed) {
            return reachable ? "Everything Conduit needs is allowed. Nothing to do in the phone's settings."
                : "Alerts and files are allowed. Plug the phone in to check the rest."
        }
        if canSetUp { return "Conduit can allow these for you, then checks each one." }
        return reachable ? "Allow these on the phone." : "Allow these on the phone. Or plug it in, and Conduit does it for you."
    }
}
