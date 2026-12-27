/// What to do on the phone itself when a permission is off. Android 15 and 16 keep the first one locked for
/// apps that didn't come from a store, until "Allow restricted settings".
extension PhoneSetup.Grant {
    public var onPhone: String {
        switch self {
        case .notificationAccess:
            return "On the phone: Settings › Apps › Conduit › ⋮ › Allow restricted settings, then turn on Notification access for Conduit."
        case .postNotifications:
            return "On the phone: Settings › Apps › Conduit › Notifications › Allow notifications."
        case .allFilesAccess:
            return "On the phone: Settings › Apps › Conduit › Permissions › Files › Allow management of all files."
        default:
            return "Open Conduit on the phone to allow it there."
        }
    }
}

extension PhoneSetup {
    public static let listenerHint =
        "Android starts it once access is on. If it stays off, turn Notification access off and on again for Conduit, or open Conduit on the phone."
}
