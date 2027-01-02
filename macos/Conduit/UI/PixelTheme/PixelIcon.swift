import AppKit
import SwiftUI

/// Renders Material Symbols Rounded glyphs with `FILL` axis morphing (`0` outlined vs `1` filled)
/// and automatic SF Symbols fallback if the bundled font is unavailable.
public struct PixelIcon: View {
    public let name: String
    public var size: CGFloat = 20
    public var isFilled: Bool = false
    public var weight: Font.Weight = .regular

    public init(_ name: String, size: CGFloat = 20, isFilled: Bool = false, weight: Font.Weight = .regular) {
        self.name = name
        self.size = size
        self.isFilled = isFilled
        self.weight = weight
    }

    /// Decoration: whatever an icon stands for is said by the name of its button or the text beside it.
    public var body: some View {
        glyph.accessibilityHidden(true)
    }

    @ViewBuilder private var glyph: some View {
        if let scalar = Self.codepoints[name],
           let font = PixelFonts.symbolFont(size: size, filled: isFilled, weight: weight) {
            Text(String(scalar))
                .font(font)
                .frame(width: size, height: size)
        } else {
            Image(systemName: Self.sfFallback(for: name, filled: isFilled))
                .font(.system(size: size * 0.85, weight: weight))
                .frame(width: size, height: size)
        }
    }

    /// Creates a tinted `NSImage` for AppKit menus or floating panels.
    @MainActor
    public static func nsImage(_ name: String, size: CGFloat = 16, filled: Bool = false, color: NSColor) -> NSImage? {
        if let scalar = codepoints[name],
           let font = PixelFonts.symbolNSFont(size: size, filled: filled, weight: .medium) {
            let str = NSAttributedString(string: String(scalar), attributes: [
                .font: font,
                .foregroundColor: color,
            ])
            let imgSize = NSSize(width: ceil(size + 2), height: ceil(size + 2))
            let img = NSImage(size: imgSize, flipped: false) { rect in
                let bounds = str.size()
                let origin = NSPoint(x: (rect.width - bounds.width) / 2, y: (rect.height - bounds.height) / 2)
                str.draw(at: origin)
                return true
            }
            img.isTemplate = false
            return img
        }
        return NSImage(systemSymbolName: sfFallback(for: name, filled: filled), accessibilityDescription: nil)
    }

    // Verified Unicode scalars from MaterialSymbolsRounded.codepoints
    private static let codepoints: [String: UnicodeScalar] = [
        "hub": "\u{e9f4}",
        "touch_app": "\u{e913}",
        "router": "\u{e328}",
        "hourglass_empty": "\u{e88b}",
        "home": "\u{e9b2}",
        "folder": "\u{e2c7}",
        "folder_open": "\u{e2c8}",
        "folder_shared": "\u{e2c9}",
        "create_new_folder": "\u{e2cc}",
        "apps": "\u{e5c3}",
        "notifications": "\u{e7f5}",
        "notifications_active": "\u{e7f7}",
        "notifications_off": "\u{e7f6}",
        "photo_camera": "\u{e412}",
        "cameraswitch": "\u{efeb}",
        "settings": "\u{e8b8}",
        "tune": "\u{e429}",
        "battery_full": "\u{e1a5}",
        "battery_charging_full": "\u{e1a3}",
        "battery_std": "\u{e1a5}",
        "battery_alert": "\u{e19c}",
        "content_paste": "\u{e14f}",
        "content_copy": "\u{e14d}",
        "screen_share": "\u{e0e2}",
        "desktop_windows": "\u{e30c}",
        "ring_volume": "\u{f0dd}",
        "volume_up": "\u{e050}",
        "volume_off": "\u{e04f}",
        "storage": "\u{e1db}",
        "hard_drive": "\u{f80e}",
        "eject": "\u{e8fb}",
        "upload_file": "\u{e9fc}",
        "download": "\u{f090}",
        "cloud_upload": "\u{e2c3}",
        "music_note": "\u{e405}",
        "skip_previous": "\u{e045}",
        "skip_next": "\u{e044}",
        "replay_10": "\u{e059}",
        "forward_10": "\u{e056}",
        "favorite": "\u{e87e}",
        "thumb_up": "\u{f577}",
        "thumb_down": "\u{f578}",
        "play_arrow": "\u{e037}",
        "pause": "\u{e034}",
        "call": "\u{f0d4}",
        "call_end": "\u{f0bc}",
        "phone_in_talk": "\u{e61d}",
        "sms": "\u{e625}",
        "chat": "\u{e0c9}",
        "security": "\u{e32a}",
        "key": "\u{e73c}",
        "check": "\u{e668}",
        "check_circle": "\u{f0be}",
        "close": "\u{e5cd}",
        "error": "\u{f8b6}",
        "warning": "\u{f083}",
        "info": "\u{e88e}",
        "shield": "\u{e9e0}",
        "lock": "\u{e899}",
        "visibility": "\u{e8f4}",
        "visibility_off": "\u{e8f5}",
        "search": "\u{ef7a}",
        "manage_search": "\u{f02f}",
        "content_paste_search": "\u{ea9b}",
        "content_paste_off": "\u{e4f8}",
        "mobile_share": "\u{f2df}",
        "notes": "\u{e26c}",
        "password": "\u{f042}",
        "qr_code": "\u{ef6b}",
        "image": "\u{e3f4}",
        "verified_user": "\u{f013}",
        "refresh": "\u{e5d5}",
        "swap_vert": "\u{e8d5}",
        "arrow_upward": "\u{e5d8}",
        "arrow_downward": "\u{e5db}",
        "arrow_back": "\u{e5c4}",
        "chevron_left": "\u{e5cb}",
        "chevron_right": "\u{e5cc}",
        "expand_more": "\u{e5cf}",
        "expand_less": "\u{e5ce}",
        "more_horiz": "\u{e5d3}",
        "more_vert": "\u{e5d4}",
        "delete": "\u{e92e}",
        "edit": "\u{f097}",
        "open_in_new": "\u{e89e}",
        "smartphone": "\u{e7ba}",
        "screenshot": "\u{f056}",
        "screenshot_monitor": "\u{ec08}",
        "photo": "\u{e693}",
        "movie": "\u{e404}",
        "audiotrack": "\u{e405}",
        "description": "\u{e873}",
        "picture_as_pdf": "\u{e415}",
        "folder_zip": "\u{eb2c}",
        "schedule": "\u{efd6}",
        "history": "\u{e8b3}",
        "clear_all": "\u{e0b8}",
        "done_all": "\u{e877}",
        "send": "\u{e163}",
        "reply": "\u{e15e}",
        "flashlight_on": "\u{f00b}",
        "flashlight_off": "\u{f00a}",
        "palette": "\u{e40a}",
        "wallpaper": "\u{e1bc}",
        "dark_mode": "\u{e51c}",
        "light_mode": "\u{e518}",
        "contrast": "\u{eb37}",
        "usb": "\u{e1e0}",
        "cable": "\u{efe6}",
        "link": "\u{e250}",
        "link_off": "\u{e16f}",
        "terminal": "\u{eb8e}",
        "build": "\u{f8cd}",
        "auto_awesome": "\u{e65f}",
        "dock_to_left": "\u{f7e5}",
        "side_navigation": "\u{e9e2}",
        "left_panel_open": "\u{f716}",
        "left_panel_close": "\u{f717}",
        "speed": "\u{e9e4}",
        "sports_esports": "\u{ea28}",
        "videocam": "\u{e04b}",
        "zoom_in": "\u{e8ff}",
        "aspect_ratio": "\u{e85b}",
        "screen_rotation": "\u{f2d5}",
        "stay_current_portrait": "\u{e7ba}",
        "layers": "\u{e53b}",
        "flip_to_front": "\u{e883}",
        "crop_free": "\u{e3c2}",
        "save": "\u{e161}",
        "file_download": "\u{f090}",
        "sync_alt": "\u{ea18}",
        "bolt": "\u{ea0b}",
        "thermostat": "\u{f076}",
        "wifi": "\u{e63e}",
        "lan": "\u{eb2f}",
        "qr_code_2": "\u{e00a}",
        "laptop_mac": "\u{e320}",
        "mic": "\u{e31d}",
        "graphic_eq": "\u{e1b8}",
        "wifi_tethering": "\u{e1e2}",
        "timer": "\u{e425}",
        "navigation": "\u{e55d}",
        "hourglass_top": "\u{ea5b}",
        "directions_run": "\u{e566}",
        "pending": "\u{ef64}",
        // PC Mode tray and Quick Settings (verified by shaping each ligature name with CoreText
        // against MaterialSymbolsRounded.ttf).
        "power_settings_new": "\u{e8ac}",
        "battery_0_bar": "\u{ebdc}",
        "battery_1_bar": "\u{ebd9}",
        "battery_2_bar": "\u{ebe0}",
        "battery_3_bar": "\u{ebdd}",
        "battery_4_bar": "\u{ebe2}",
        "battery_5_bar": "\u{ebd4}",
        "battery_6_bar": "\u{ebd2}",
        "mobile_off": "\u{e201}",
        "auto_awesome_mosaic": "\u{e660}",
        "add": "\u{e145}",
        "remove": "\u{e15b}",
        // PC Mode Quick Settings and window controls (checked against the bundled font's glyph names).
        "wifi_off": "\u{e648}",
        "signal_cellular_alt": "\u{e202}",
        "mobiledata_off": "\u{f034}",
        "bluetooth": "\u{e1a7}",
        "bluetooth_disabled": "\u{e1a9}",
        "airplanemode_active": "\u{e195}",
        "airplanemode_inactive": "\u{e194}",
        "vibration": "\u{e62d}",
        "do_not_disturb_on": "\u{e644}",
        "location_on": "\u{e0c8}",
        "location_off": "\u{e0c7}",
        "qr_code_scanner": "\u{f206}",
        "minimize": "\u{e931}",
        "crop_square": "\u{e3c6}",
        "filter_none": "\u{e3e0}",
        "grid_view": "\u{e9b0}",
        "view_list": "\u{e8ef}",
        "open_in_full": "\u{f1ce}",
        "close_fullscreen": "\u{f1cf}",
        "vertical_split": "\u{e949}",
        "mouse": "\u{e323}",
        "keyboard": "\u{e312}",
        "stop_circle": "\u{ef71}",
        "circle": "\u{ef4a}",
        "restart_alt": "\u{f053}",
        "volume_down": "\u{e04d}",
        // Camera recording (checked against the bundled font's glyph names).
        "fiber_manual_record": "\u{e061}",
        "mic_off": "\u{e02b}",
        // A call (checked against the bundled font's glyph names).
        "dialpad": "\u{e0bc}",
        "contacts": "\u{e0ba}",
        "person": "\u{e7fd}",
        "star": "\u{e838}",
        "headphones": "\u{f01f}",
        // App details (checked against the bundled font's glyph names).
        "push_pin": "\u{f10d}",
        "block": "\u{e14b}",
        "cleaning_services": "\u{f0ff}",
    ]

    private static func sfFallback(for name: String, filled: Bool) -> String {
        switch name {
        case "hub": return "point.3.connected.trianglepath.dotted"
        case "home": return filled ? "house.fill" : "house"
        case "folder", "folder_open", "folder_shared": return filled ? "folder.fill" : "folder"
        case "create_new_folder": return "folder.badge.plus"
        case "apps": return "square.grid.2x2" + (filled ? ".fill" : "")
        case "notifications", "notifications_active": return filled ? "bell.fill" : "bell"
        case "notifications_off": return "bell.slash"
        case "photo_camera": return filled ? "camera.fill" : "camera"
        case "cameraswitch": return "arrow.triangle.2.circlepath.camera"
        case "settings", "tune": return "gearshape" + (filled ? ".fill" : "")
        case "battery_charging_full": return "battery.100.bolt"
        case "battery_full", "battery_std": return "battery.75"
        case "battery_alert": return "battery.25"
        case "content_paste": return "doc.on.clipboard" + (filled ? ".fill" : "")
        case "content_copy": return "doc.on.doc"
        case "screen_share": return "rectangle.on.rectangle"
        case "desktop_windows": return "desktopcomputer"
        case "ring_volume": return "bell.badge"
        case "dialpad": return "circle.grid.3x3.fill"
        case "contacts": return "person.crop.rectangle.fill"
        case "person": return "person.fill"
        case "star": return "star.fill"
        case "headphones": return "headphones"
        case "volume_up": return "speaker.wave.2.fill"
        case "volume_off": return "speaker.slash.fill"
        case "storage", "hard_drive": return "internaldrive"
        case "eject": return "eject.fill"
        case "upload_file", "cloud_upload": return "arrow.up.doc"
        case "download", "file_download", "save": return "arrow.down.circle"
        case "music_note", "audiotrack": return "music.note"
        case "skip_previous": return "backward.fill"
        case "skip_next": return "forward.fill"
        case "replay_10": return "gobackward.10"
        case "forward_10": return "goforward.10"
        case "favorite": return filled ? "heart.fill" : "heart"
        case "thumb_up": return filled ? "hand.thumbsup.fill" : "hand.thumbsup"
        case "thumb_down": return filled ? "hand.thumbsdown.fill" : "hand.thumbsdown"
        case "play_arrow": return "play.fill"
        case "pause": return "pause.fill"
        case "call", "phone_in_talk": return "phone.fill"
        case "call_end": return "phone.down.fill"
        case "sms", "chat": return "message" + (filled ? ".fill" : "")
        case "security", "shield": return "checkmark.shield"
        case "key": return "key.fill"
        case "check": return "checkmark"
        case "check_circle": return "checkmark.circle.fill"
        case "close": return "xmark"
        case "error", "warning": return "exclamationmark.triangle.fill"
        case "info": return "info.circle"
        case "lock": return "lock.fill"
        case "visibility": return "eye"
        case "visibility_off": return "eye.slash"
        case "search", "manage_search": return "magnifyingglass"
        case "content_paste_search", "content_paste_off": return "doc.on.clipboard"
        case "mobile_share": return "square.and.arrow.up"
        case "notes": return "text.alignleft"
        case "password": return "ellipsis.rectangle"
        case "qr_code": return "qrcode"
        case "image": return "photo"
        case "verified_user": return "checkmark.shield"
        case "refresh": return "arrow.clockwise"
        case "swap_vert": return "arrow.up.arrow.down"
        case "arrow_upward": return "arrow.up"
        case "arrow_downward": return "arrow.down"
        case "arrow_back", "chevron_left": return "chevron.left"
        case "chevron_right": return "chevron.right"
        case "expand_more": return "chevron.down"
        case "expand_less": return "chevron.up"
        case "more_horiz": return "ellipsis"
        case "more_vert": return "ellipsis"
        case "delete": return "trash"
        case "edit": return "pencil"
        case "open_in_new": return "arrow.up.right.square"
        case "smartphone", "stay_current_portrait": return "iphone"
        case "screenshot", "screenshot_monitor", "crop_free": return "camera.viewfinder"
        case "photo": return "photo"
        case "movie": return "film"
        case "description": return "doc.text"
        case "picture_as_pdf": return "doc.richtext"
        case "folder_zip": return "archivebox"
        case "schedule", "history": return "clock"
        case "clear_all", "done_all": return "checkmark.circle"
        case "send", "reply": return "paperplane.fill"
        case "flashlight_on": return "flashlight.on.fill"
        case "flashlight_off": return "flashlight.off.fill"
        case "palette": return "paintpalette.fill"
        case "wallpaper": return "photo.on.rectangle"
        case "dark_mode": return "moon.fill"
        case "light_mode": return "sun.max.fill"
        case "contrast": return "circle.lefthalf.filled"
        case "usb", "cable", "link": return "cable.connector"
        case "link_off": return "cable.connector.slash"
        case "terminal", "build": return "wrench.and.screwdriver"
        case "auto_awesome": return "sparkles"
        case "dock_to_left", "side_navigation", "left_panel_open", "left_panel_close": return "sidebar.left"
        case "speed": return "gauge.medium"
        case "sports_esports": return "gamecontroller"
        case "videocam": return "video.fill"
        case "zoom_in": return "plus.magnifyingglass"
        case "aspect_ratio": return "aspectratio"
        case "screen_rotation": return "rotate.right"
        case "layers", "flip_to_front": return "square.2.layers.3d"
        case "sync_alt": return "arrow.left.arrow.right"
        case "bolt": return "bolt.fill"
        case "thermostat": return "thermometer.medium"
        case "wifi": return "wifi"
        case "lan": return "network"
        case "qr_code_2": return "qrcode"
        case "laptop_mac": return "laptopcomputer"
        case "mic": return "mic"
        case "graphic_eq": return "waveform"
        case "wifi_tethering": return "dot.radiowaves.left.and.right"
        case "timer": return "timer"
        case "navigation": return filled ? "location.north.fill" : "location.north"
        case "hourglass_top": return "hourglass"
        case "directions_run": return "figure.run"
        case "pending": return "ellipsis.circle"
        case "power_settings_new": return "power"
        case "battery_0_bar", "battery_1_bar": return "battery.0"
        case "battery_2_bar", "battery_3_bar": return "battery.25"
        case "battery_4_bar": return "battery.50"
        case "battery_5_bar", "battery_6_bar": return "battery.75"
        case "mobile_off": return "iphone.slash"
        case "auto_awesome_mosaic": return "rectangle.3.group"
        case "add": return "plus"
        case "remove": return "minus"
        case "wifi_off": return "wifi.slash"
        case "signal_cellular_alt": return "cellularbars"
        case "mobiledata_off": return "antenna.radiowaves.left.and.right.slash"
        case "bluetooth", "bluetooth_disabled": return "dot.radiowaves.left.and.right"
        case "airplanemode_active", "airplanemode_inactive": return "airplane"
        case "vibration": return "iphone.radiowaves.left.and.right"
        case "do_not_disturb_on": return filled ? "moon.fill" : "moon"
        case "location_on": return filled ? "location.fill" : "location"
        case "location_off": return "location.slash"
        case "qr_code_scanner": return "qrcode.viewfinder"
        case "minimize": return "minus"
        case "crop_square": return "square"
        case "filter_none": return "square.on.square"
        case "grid_view": return "square.grid.2x2"
        case "view_list": return "list.bullet"
        case "open_in_full": return "arrow.up.left.and.arrow.down.right"
        case "close_fullscreen": return "arrow.down.right.and.arrow.up.left"
        case "vertical_split": return "rectangle.split.2x1"
        case "mouse": return "computermouse"
        case "keyboard": return "keyboard"
        case "stop_circle": return filled ? "stop.circle.fill" : "stop.circle"
        case "circle": return filled ? "circle.fill" : "circle"
        case "restart_alt": return "arrow.counterclockwise"
        case "volume_down": return "speaker.wave.1"
        case "push_pin": return filled ? "pin.fill" : "pin"
        case "block": return "nosign"
        case "touch_app": return "hand.tap"
        case "cleaning_services": return "paintbrush"
        default: return "circle"
        }
    }
}
