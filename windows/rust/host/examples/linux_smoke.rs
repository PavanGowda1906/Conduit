//! Read-only smoke test of the Linux host services on the current desktop session. Prints
//! geometry, counts and paths only: never clipboard contents.
//!
//! `cargo run -p conduit_host --example linux_smoke`             session check
//! `cargo run -p conduit_host --example linux_smoke -- windows <pid>`   that process's X11 windows
//! `cargo run -p conduit_host --example linux_smoke -- paints <pid>`    whether its X11 windows show
//!                                                                     anything (distinct colours)

fn main() {
    #[cfg(target_os = "linux")]
    {
        use conduit_host::*;
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("paints") {
            let pids: Vec<u32> = args[2..].iter().filter_map(|a| a.parse().ok()).collect();
            for w in winmgmt::windows_of(&pids) {
                println!("window {:#x} {:?}: {}", w.hwnd, w.title, paint_report(w.hwnd));
            }
            return;
        }
        if args.get(1).map(String::as_str) == Some("windows") {
            let pids: Vec<u32> = args[2..].iter().filter_map(|a| a.parse().ok()).collect();
            for w in winmgmt::windows_of(&pids) {
                println!(
                    "window {:#x} pid {} {:?} {}x{}+{}+{} visible={} minimized={} foreground={}",
                    w.hwnd, w.pid, w.title, w.width, w.height, w.x, w.y, w.visible, w.minimized, w.foreground
                );
            }
            return;
        }
        println!("session: XDG_SESSION_TYPE={:?} DISPLAY set={} WAYLAND_DISPLAY set={}",
            std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
            linux_x11::has_display(),
            std::env::var_os("WAYLAND_DISPLAY").is_some());
        println!("computer name: {:?}", host::computer_name());
        println!("settings dir: {:?}", settings::app_dir());
        println!("wallpaper: {:?}", host::desktop_wallpaper_path());
        println!("wifi gateways: {:?}", gateway::wifi_gateways_v4());
        println!("adb: {:?}", adb::locate_adb());
        for m in winmgmt::monitors() {
            println!("monitor: {}x{}+{}+{} work {}x{}+{}+{} scale {} primary {}",
                m.width, m.height, m.x, m.y, m.work_width, m.work_height, m.work_x, m.work_y, m.scale, m.primary);
        }
        let fg = hotkeys::foreground_process_id();
        println!("foreground pid: {fg} (0 = a native Wayland window is in front)");
        let formats = linux_desktop::clipboard_formats();
        println!("clipboard formats offered: {:?}", formats.as_ref().map(Vec::len));
        println!("clipboard marked secret: {}", clipboard::is_concealed());
        let hk = hotkeys::Hotkeys::start(|id| println!("hotkey {id} pressed"));
        println!("hotkeys available: {}", hk.is_some());
        if let Some(h) = hk {
            // Ctrl+Alt+F11: grab and release again.
            let ok = h.register(1, hotkeys::MOD_CONTROL | hotkeys::MOD_ALT, 0x7A);
            println!("grab Ctrl+Alt+F11: {ok}");
            h.unregister(1);
        }
        match creds::load() {
            Ok(c) => println!("secret service: reachable, paired = {}", c.is_some()),
            Err(e) => println!("secret service: {e}"),
        }
    }
}

/// Distinct colours in a 64x64 grid sampled from the window (1-2 = blank). Pixel values only.
#[cfg(target_os = "linux")]
fn paint_report(hwnd: i64) -> String {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};
    let Ok((conn, _)) = x11rb::connect(None) else { return "no X display".into() };
    let Ok(win) = u32::try_from(hwnd) else { return "bad id".into() };
    let Some(geo) = conn.get_geometry(win).ok().and_then(|c| c.reply().ok()) else { return "gone".into() };
    let Some(img) = conn.get_image(ImageFormat::Z_PIXMAP, win, 0, 0, geo.width, geo.height, !0).ok().and_then(|c| c.reply().ok())
    else {
        return "GetImage failed".into();
    };
    let (w, h) = (usize::from(geo.width), usize::from(geo.height));
    let bpp = img.data.len() / (w * h).max(1);
    let mut colours = std::collections::HashSet::new();
    for gy in 0..64 {
        for gx in 0..64 {
            let (x, y) = (gx * w / 64, gy * h / 64);
            let i = (y * w + x) * bpp;
            if let Some(px) = img.data.get(i..i + bpp.min(4)) {
                colours.insert(px.to_vec());
            }
        }
    }
    let _ = conn.flush();
    format!("{}x{} depth {} -> {} distinct colours ({})", w, h, img.depth, colours.len(), if colours.len() <= 2 { "BLANK" } else { "painted" })
}
