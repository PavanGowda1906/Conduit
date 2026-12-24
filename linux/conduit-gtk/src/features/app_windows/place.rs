//! Where an App Window appears on the desktop (pure; the IPC lives in `super`).
//!
//! An App Window is a phone app on its own virtual display, so it should look like a phone app:
//! a floating, phone-shaped window (portrait or landscape, sized from the virtual display), in
//! the middle of the focused monitor, with later windows cascading down and to the right. It is
//! never tiled or fullscreen.
//!
//! On Hyprland with the Lua config (0.57+) a window rule is installed before scrcpy maps its
//! window (`eval hl.window_rule({...})`), so the window appears floating, at its final size and
//! centred: no tiled flash. The rule matches the scrcpy class and this window's exact title only.
//! Its title pattern is built from ASCII letters, digits and spaces of the title, every other
//! run of characters becoming `.+`, so the Lua string and the regex can never be escaped from.
//! Rules live until Hyprland reloads its config; identical rules are installed once per run.
//! After the window maps, its address is found by pid and title and the geometry is checked and
//! corrected with ordinary dispatches (float, resize, move, leave fullscreen, focus), which also
//! covers legacy Hyprland builds without `eval`.

use conduit_platform::hyprland::{Geometry, HyprMonitor, HyprWindow, WindowAddress};

/// Share of the usable monitor height a portrait window takes.
pub const PORTRAIT_HEIGHT_SHARE: f64 = 0.82;
/// Share of the usable monitor width a landscape window takes.
pub const LANDSCAPE_WIDTH_SHARE: f64 = 0.60;
/// Most of the usable width or height any window takes (keeps a margin around it).
const MAX_SHARE: f64 = 0.92;
/// Cascade offset per already-open App Window, and how many steps before it wraps.
pub const CASCADE_STEP: i32 = 36;
pub const CASCADE_SLOTS: usize = 6;
/// Smallest window side, logical px.
const MIN_SIDE: i32 = 160;
/// The phone size used when `wm size` gives no answer (a common 20:9 phone).
pub const FALLBACK_PHONE: (u32, u32) = (1080, 2400);
/// Geometry differences up to this many px are left alone (rounding, borders).
pub const TOLERANCE: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Orientation {
    #[default]
    Portrait,
    Landscape,
}

/// The virtual display size for `orientation` from the phone's own display size (either way
/// round): portrait is taller than wide, landscape wider than tall. Even sizes (encoders like
/// them).
pub fn display_size(phone: (u32, u32), orientation: Orientation) -> (u32, u32) {
    let (a, b) = phone;
    let (short, long) = (a.min(b) & !1, a.max(b) & !1);
    let (short, long) = (short.max(64), long.max(64));
    match orientation {
        Orientation::Portrait => (short, long),
        Orientation::Landscape => (long, short),
    }
}

/// The window size (logical px) for a virtual display of `display` inside `area`: the display's
/// aspect ratio exactly, a comfortable share of the monitor, never larger than the area.
pub fn window_size(display: (u32, u32), area: Geometry) -> (i32, i32) {
    let (dw, dh) = (f64::from(display.0.max(1)), f64::from(display.1.max(1)));
    let aspect = dw / dh;
    let (aw, ah) = (f64::from(area.width.max(1)), f64::from(area.height.max(1)));
    let (mut w, mut h) = if dh >= dw {
        let h = ah * PORTRAIT_HEIGHT_SHARE;
        (h * aspect, h)
    } else {
        let w = aw * LANDSCAPE_WIDTH_SHARE;
        (w, w / aspect)
    };
    // Fit inside the area with a margin, keeping the aspect.
    let fit = ((aw * MAX_SHARE) / w).min((ah * MAX_SHARE) / h).min(1.0);
    w *= fit;
    h *= fit;
    let w = (w.round() as i32).max(MIN_SIDE).min(area.width.max(MIN_SIDE));
    let h = (h.round() as i32).max(MIN_SIDE).min(area.height.max(MIN_SIDE));
    (w, h)
}

/// Centred in `area`, moved by `slot` cascade steps, kept inside the area.
pub fn geometry(size: (i32, i32), area: Geometry, slot: usize) -> Geometry {
    let (w, h) = size;
    let step = CASCADE_STEP * (slot % CASCADE_SLOTS) as i32;
    let cx = area.x + (area.width - w) / 2 + step;
    let cy = area.y + (area.height - h) / 2 + step;
    let max_x = area.x + (area.width - w).max(0);
    let max_y = area.y + (area.height - h).max(0);
    Geometry {
        x: cx.clamp(area.x, max_x),
        y: cy.clamp(area.y, max_y),
        width: w,
        height: h,
    }
}

/// The monitor new windows go to: the focused one, else the first enabled one.
pub fn target_monitor(monitors: &[HyprMonitor]) -> Option<&HyprMonitor> {
    monitors
        .iter()
        .find(|m| m.focused && !m.disabled)
        .or_else(|| monitors.iter().find(|m| !m.disabled))
}

/// The regex for exactly `title`: ASCII letters, digits and single spaces as they are, every
/// other run of characters as `.+`, anchored. Only `[A-Za-z0-9 .+^$]` can appear in the result,
/// so it is safe inside a double-quoted Lua string and cannot change the rule's structure.
pub fn title_pattern(title: &str) -> String {
    let mut out = String::from("^");
    let mut wild = false;
    for c in title.chars() {
        if c.is_ascii_alphanumeric() || c == ' ' {
            out.push(c);
            wild = false;
        } else if !wild {
            out.push_str(".+");
            wild = true;
        }
    }
    out.push('$');
    out
}

/// The `eval` request that makes Hyprland (Lua config) open this window floating, at `size`,
/// centred. `None` for sizes outside a sane range.
pub fn float_rule_request(title: &str, size: (i32, i32)) -> Option<String> {
    let (w, h) = size;
    if !(MIN_SIDE..=16_384).contains(&w) || !(MIN_SIDE..=16_384).contains(&h) {
        return None;
    }
    Some(format!(
        "eval hl.window_rule({{ match = {{ class = \"^scrcpy$\", title = \"{}\" }}, float = true, size = \"{w} {h}\", center = true, keep_aspect_ratio = true }})",
        title_pattern(title)
    ))
}

/// The request that takes `window` out of fullscreen or maximized state (Lua config).
pub fn leave_fullscreen_requests(window: &WindowAddress) -> [String; 2] {
    [
        format!("dispatch hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = \"unset\", window = \"address:{window}\" }})"),
        format!("dispatch hl.dsp.window.fullscreen({{ mode = \"maximized\", action = \"unset\", window = \"address:{window}\" }})"),
    ]
}

/// The mapped Conduit window of scrcpy process `pid`, if it is there yet: the one titled
/// exactly `title` first, else any Conduit-titled window of that process.
pub fn find_window<'a>(windows: &'a [HyprWindow], pid: u32, title: &str) -> Option<&'a HyprWindow> {
    let mine = |w: &&HyprWindow| w.mapped && u32::try_from(w.pid).is_ok_and(|p| p == pid) && w.is_conduit(&[pid]);
    windows
        .iter()
        .filter(mine)
        .find(|w| w.conduit_title.as_deref() == Some(title))
        .or_else(|| windows.iter().find(mine))
}

/// Whether `window` already sits where it should (floating, not fullscreen, within tolerance).
pub fn is_placed(window: &HyprWindow, want: Geometry) -> bool {
    let g = window.geometry;
    window.floating
        && !window.fullscreen
        && (g.width - want.width).abs() <= TOLERANCE
        && (g.height - want.height).abs() <= TOLERANCE
        && (g.x - want.x).abs() <= TOLERANCE
        && (g.y - want.y).abs() <= TOLERANCE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Geometry {
        // 2560x1600 at 1.25 with a 40 px bar on top.
        Geometry { x: 0, y: 40, width: 2048, height: 1240 }
    }

    #[test]
    fn display_sizes_follow_orientation() {
        assert_eq!(display_size((1260, 2800), Orientation::Portrait), (1260, 2800));
        assert_eq!(display_size((2800, 1260), Orientation::Portrait), (1260, 2800));
        assert_eq!(display_size((1260, 2800), Orientation::Landscape), (2800, 1260));
        assert_eq!(display_size((1081, 2401), Orientation::Portrait), (1080, 2400));
    }

    #[test]
    fn portrait_windows_are_phone_shaped_and_fit() {
        let (w, h) = window_size((1260, 2800), area());
        assert_eq!(h, (1240.0 * PORTRAIT_HEIGHT_SHARE).round() as i32);
        let aspect = f64::from(w) / f64::from(h);
        assert!((aspect - 1260.0 / 2800.0).abs() < 0.01, "{aspect}");
        // Never larger than the area, even on a short, wide monitor.
        let short = Geometry { x: 0, y: 0, width: 3000, height: 400 };
        let (_, h) = window_size((1260, 2800), short);
        assert!(h <= 400);
    }

    #[test]
    fn landscape_windows_are_wide_and_fit() {
        let (w, h) = window_size((2800, 1260), area());
        assert!(w > h);
        assert!(w <= 2048 && h <= 1240);
        let aspect = f64::from(w) / f64::from(h);
        assert!((aspect - 2800.0 / 1260.0).abs() < 0.02, "{aspect}");
        // A portrait monitor caps the width.
        let tall = Geometry { x: 0, y: 0, width: 900, height: 1600 };
        let (w, _) = window_size((2800, 1260), tall);
        assert!(w <= 900);
    }

    #[test]
    fn windows_centre_and_cascade_inside_the_area() {
        let a = area();
        let g0 = geometry((500, 1000), a, 0);
        assert_eq!((g0.x, g0.y), ((2048 - 500) / 2, 40 + (1240 - 1000) / 2));
        let g1 = geometry((500, 1000), a, 1);
        assert_eq!((g1.x - g0.x, g1.y - g0.y), (CASCADE_STEP, CASCADE_STEP));
        // Wraps after the last slot and never leaves the area.
        assert_eq!(geometry((500, 1000), a, CASCADE_SLOTS), g0);
        let big = geometry((2048, 1240), a, 3);
        assert_eq!((big.x, big.y), (0, 40));
    }

    #[test]
    fn title_patterns_are_inert() {
        assert_eq!(title_pattern("Conduit · Chat"), "^Conduit .+ Chat$");
        assert_eq!(title_pattern("Conduit · \"x\" }) os.exit() --"), "^Conduit .+ .+x.+ .+ os.+exit.+ .+$");
        let p = title_pattern("Conduit · 微信 \\ \n ' ]]");
        assert!(p.chars().all(|c| c.is_ascii_alphanumeric() || " .+^$".contains(c)), "{p}");
        let rule = float_rule_request("Conduit · \"a\"", (500, 1000)).expect("rule");
        // Exactly the template's quotes: class, title, size.
        assert_eq!(rule.matches('"').count(), 6);
        assert!(rule.starts_with("eval hl.window_rule({ match = { class = \"^scrcpy$\""));
        assert!(rule.contains("size = \"500 1000\""));
        assert!(float_rule_request("Conduit · A", (0, 1000)).is_none());
        assert!(float_rule_request("Conduit · A", (500, 99_999)).is_none());
    }

    #[test]
    fn windows_are_found_by_pid_and_exact_title() {
        let json = r#"[
            {"address":"0x1","mapped":true,"at":[0,0],"size":[10,10],"class":"scrcpy","title":"Conduit · Chat","pid":42,"floating":false},
            {"address":"0x2","mapped":true,"at":[0,0],"size":[10,10],"class":"scrcpy","title":"Conduit · Chat","pid":43,"floating":true},
            {"address":"0x3","mapped":true,"at":[0,0],"size":[10,10],"class":"firefox","title":"Conduit · Chatter","pid":99}
        ]"#;
        let wins = conduit_platform::hyprland::parse_clients(json.as_bytes()).expect("clients");
        assert_eq!(find_window(&wins, 43, "Conduit · Chat").map(|w| w.address.as_str()), Some("0x2"));
        assert_eq!(find_window(&wins, 42, "Conduit · Chat").map(|w| w.address.as_str()), Some("0x1"));
        assert!(find_window(&wins, 44, "Conduit · Chat").is_none());
        assert_eq!(find_window(&wins, 42, "Conduit · Chatter").map(|w| w.address.as_str()), Some("0x1"));
        let w = find_window(&wins, 43, "Conduit · Chat").expect("window");
        assert!(is_placed(w, Geometry { x: 3, y: -2, width: 14, height: 8 }));
        assert!(!is_placed(w, Geometry { x: 30, y: 0, width: 10, height: 10 }));
        let tiled = find_window(&wins, 42, "Conduit · Chat").expect("window");
        assert!(!is_placed(tiled, tiled.geometry));
    }

    #[test]
    fn fullscreen_requests_name_the_window() {
        let a = WindowAddress::parse("0xABC").expect("address");
        let r = leave_fullscreen_requests(&a);
        assert!(r.iter().all(|s| s.contains("address:0xabc") && s.contains("action = \"unset\"")));
    }
}
