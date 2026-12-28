/// What to do on the phone itself when a permission is off. The way there differs from maker to maker; the phone's
/// own app opens the right page on each, and says what to do when Android keeps it locked ("Restricted settings").
extension PhoneSetup.Grant {
    public var onPhone: String {
        switch self {
        case .notificationAccess:
            return "On the phone, open Conduit › Setup › Notification access. If Android calls it a restricted setting, the same page says how to allow it."
        case .postNotifications:
            return "On the phone, open Conduit › Setup › Show notifications."
        case .allFilesAccess:
            return "On the phone, open Conduit › Setup › All files access."
        default:
            return "On the phone, open Conduit › Setup to allow it there."
        }
    }
}

extension PhoneSetup {
    public static let listenerHint =
        "Android starts it once access is on. If it stays off, turn Notification access off and on again for Conduit, or open Conduit on the phone."
}
