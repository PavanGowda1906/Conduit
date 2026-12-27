import Foundation

/// Maps a Mac key press in the no-adb mirror to what the phone should do (`media.key`,
/// `media.text`, `media.edit`). Pure: AppKit passes in the key code, characters and modifiers.
/// Shortcuts the Mac itself uses (Cmd+W, Cmd+Q, Cmd+Tab...) map to `.ignore` and stay the Mac's.
public enum PhoneKeys {
    public enum Action: Equatable, Sendable {
        case text(String)
        /// Android `KEYCODE_*` and `META_*_ON` bits.
        case key(code: UInt16, meta: UInt32)
        case edit(PhoneInputQueue.Edit)
        /// Cmd+V: the Mac's clipboard text goes in as typed text.
        case pasteFromMac
        /// Escape: the phone's Back.
        case back
        case ignore
    }

    // Android `KeyEvent` values.
    static let enter: UInt16 = 66, tab: UInt16 = 61, del: UInt16 = 67, forwardDel: UInt16 = 112
    static let moveHome: UInt16 = 122, moveEnd: UInt16 = 123, pageUp: UInt16 = 92, pageDown: UInt16 = 93
    static let up: UInt16 = 19, down: UInt16 = 20, left: UInt16 = 21, right: UInt16 = 22, z: UInt16 = 54
    static let metaShift: UInt32 = 0x1, metaCtrl: UInt32 = 0x1000

    // macOS virtual key codes (Carbon `kVK_*`).
    static let vkReturn: UInt16 = 36, vkKeypadEnter: UInt16 = 76, vkTab: UInt16 = 48, vkDelete: UInt16 = 51
    static let vkEscape: UInt16 = 53, vkForwardDelete: UInt16 = 117, vkHome: UInt16 = 115, vkEnd: UInt16 = 119
    static let vkPageUp: UInt16 = 116, vkPageDown: UInt16 = 121
    static let vkLeft: UInt16 = 123, vkRight: UInt16 = 124, vkDown: UInt16 = 125, vkUp: UInt16 = 126

    public static func map(
        keyCode: UInt16,
        characters: String?,
        charactersIgnoringModifiers: String?,
        command: Bool,
        shift: Bool,
        option: Bool,
        control: Bool
    ) -> Action {
        if keyCode == vkEscape { return .back }
        let shiftMeta = shift ? metaShift : 0
        if command {
            switch keyCode {
            case vkLeft: return .key(code: moveHome, meta: shiftMeta)
            case vkRight: return .key(code: moveEnd, meta: shiftMeta)
            case vkUp: return .key(code: moveHome, meta: metaCtrl | shiftMeta)
            case vkDown: return .key(code: moveEnd, meta: metaCtrl | shiftMeta)
            default: break
            }
            switch charactersIgnoringModifiers?.lowercased() {
            case "a": return .edit(.selectAll)
            case "c": return .edit(.copy)
            case "x": return .edit(.cut)
            case "v": return .pasteFromMac
            case "z": return .key(code: z, meta: metaCtrl | shiftMeta)
            default: return .ignore
            }
        }
        if control { return .ignore }
        // Option moves and deletes by word, as Ctrl does on Android.
        let wordMeta = option ? metaCtrl : 0
        switch keyCode {
        case vkReturn, vkKeypadEnter: return .key(code: enter, meta: shiftMeta)
        case vkTab: return .key(code: tab, meta: shiftMeta)
        case vkDelete: return .key(code: del, meta: wordMeta)
        case vkForwardDelete: return .key(code: forwardDel, meta: wordMeta)
        case vkHome: return .key(code: moveHome, meta: shiftMeta)
        case vkEnd: return .key(code: moveEnd, meta: shiftMeta)
        case vkPageUp: return .key(code: pageUp, meta: 0)
        case vkPageDown: return .key(code: pageDown, meta: 0)
        case vkLeft: return .key(code: left, meta: shiftMeta | wordMeta)
        case vkRight: return .key(code: right, meta: shiftMeta | wordMeta)
        case vkUp: return .key(code: up, meta: shiftMeta)
        case vkDown: return .key(code: down, meta: shiftMeta)
        default: break
        }
        guard let chars = characters, !chars.isEmpty, isPrintable(chars) else { return .ignore }
        return .text(chars)
    }

    /// No control characters and none of AppKit's function-key code points (U+F700...U+F8FF).
    static func isPrintable(_ s: String) -> Bool {
        s.unicodeScalars.allSatisfy { u in
            !(u.value < 0x20 || u.value == 0x7F || (0xF700...0xF8FF).contains(u.value))
        }
    }
}
