//! Phone-sized floating windows: the in-app viewer's pop-out window and the scrcpy Mirror and
//! Camera windows open at the phone's true aspect, scaled to fit the monitor height (like a phone
//! floating window), never stretched over a tile or the whole screen.
//!
//! On Hyprland a new window is tiled by default, so once the window maps it is floated, sized
//! and centred through Hyprland IPC (`conduit_platform::hyprland`, no `hyprctl`). Elsewhere the
//! requested size (GTK default size, scrcpy `--window-width/--window-height`) is what applies.
//!
//! Only windows whose title starts with `Conduit · ` are matched (the IPC parser drops every
//! other title), and when a pid is known it must match too.

use conduit_platform::hyprland::{Dispatch, Geometry, Hyprland};
use gtk::prelude::*;
use std::time::Duration;

/// The tallest a phone window gets, as a share of the monitor height.
const HEIGHT_SHARE: f64 = 0.86;
/// The widest a portrait / landscape window gets, as a share of the monitor width.
const PORTRAIT_WIDTH_SHARE: f64 = 0.9;
const LANDSCAPE_WIDTH_SHARE: f64 = 0.72;
/// Smallest window side.
const MIN_SIDE: f64 = 200.0;

/// Window size (logical px) for content of aspect `aspect` (width / height) plus `chrome_h` px of
/// header and controls, inside a monitor area of `area` (logical px).
pub fn fit_window(aspect: f64, chrome_h: i32, area: (i32, i32)) -> (i32, i32) {
    let aspect = if aspect.is_finite() && aspect > 0.05 { aspect } else { 0.45 };
    let (aw, ah) = (f64::from(area.0.max(320)), f64::from(area.1.max(320)));
    let chrome = f64::from(chrome_h.max(0));
    let max_w = aw * if aspect >= 1.0 { LANDSCAPE_WIDTH_SHARE } else { PORTRAIT_WIDTH_SHARE };
    let mut h = (ah * HEIGHT_SHARE - chrome).max(MIN_SIDE);
    let mut w = h * aspect;
    if w > max_w {
        w = max_w;
        h = w / aspect;
    }
    (w.round().max(MIN_SIDE) as i32, (h + chrome).round().max(MIN_SIDE) as i32)
}

/// `size` centred in `area` (and clamped to it).
pub fn centered(area: Geometry, size: (i32, i32)) -> Geometry {
    let w = size.0.clamp(1, area.width.max(1));
    let h = size.1.clamp(1, area.height.max(1));
    Geometry { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

/// The monitor (logical px) `widget`'s window is on, else the first monitor, else 1920 x 1080.
pub fn monitor_area(widget: Option<&gtk::Widget>) -> (i32, i32) {
    let Some(display) = gtk::gdk::Display::default() else { return (1920, 1080) };
    let on_widget = widget
        .and_then(|w| w.native())
        .and_then(|n| n.surface())
        .and_then(|s| display.monitor_at_surface(&s));
    let monitor = on_widget.or_else(|| {
        display.monitors().item(0).and_then(|o| o.downcast::<gtk::gdk::Monitor>().ok())
    });
    match monitor {
        Some(m) => {
            let g = m.geometry();
            (g.width(), g.height())
        }
        None => (1920, 1080),
    }
}

/// True in a Hyprland session (the IPC socket can be found).
pub fn is_hyprland() -> bool {
    Hyprland::detect().is_ok()
}

/// Waits up to `wait` for the window titled `title` (and owned by `pid` when given) to map, then
/// floats it, gives it `size` (or a fit for `aspect` when `size` is `None`) and centres it on
/// its monitor. `false` when Hyprland is not running or the window never showed up.
pub async fn float_on_hyprland(
    title: String,
    pid: Option<u32>,
    size: Option<(i32, i32)>,
    aspect: f64,
    chrome_h: i32,
    wait: Duration,
) -> bool {
    let Ok(hypr) = Hyprland::connect().await else { return false };
    let deadline = tokio::time::Instant::now() + wait;
    let window = loop {
        if let Ok(list) = hypr.clients().await {
            let found = list.into_iter().find(|w| {
                w.mapped
                    && w.conduit_title.as_deref() == Some(title.as_str())
                    && pid.is_none_or(|p| u32::try_from(w.pid).is_ok_and(|q| q == p))
            });
            if let Some(w) = found {
                break w;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    };
    let Ok(monitors) = hypr.monitors().await else { return false };
    let Some(monitor) = monitors.iter().find(|m| m.id == window.monitor).or_else(|| monitors.iter().find(|m| m.focused))
    else {
        return false;
    };
    let area = monitor.usable_area();
    let size = size.unwrap_or_else(|| fit_window(aspect, chrome_h, (area.width, area.height)));
    let place = centered(area, size);
    hypr.dispatch_batch(&Dispatch::place(&window.address, place, !window.floating)).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_phone_fits_the_monitor_height() {
        // 2560 x 1440 at 1.25 scale = 2048 x 1152 logical.
        let (w, h) = fit_window(1260.0 / 2800.0, 90, (2048, 1152));
        assert_eq!(h, (1152.0 * HEIGHT_SHARE).round() as i32);
        let screen_h = f64::from(h - 90);
        assert!((f64::from(w) / screen_h - 0.45).abs() < 0.01, "true aspect, not stretched");
        assert!(w < 2048 / 2, "a phone-sized window, not full screen");
    }

    #[test]
    fn landscape_content_is_capped_by_width() {
        let (w, h) = fit_window(16.0 / 9.0, 0, (1280, 1024));
        assert_eq!(w, (1280.0 * LANDSCAPE_WIDTH_SHARE).round() as i32);
        assert!((f64::from(w) / f64::from(h) - 16.0 / 9.0).abs() < 0.02);
        // Garbage aspect falls back to a phone.
        let (w, h) = fit_window(f64::NAN, 0, (1920, 1080));
        assert!(w < h);
    }

    #[test]
    fn centred_and_clamped() {
        let area = Geometry { x: 100, y: 40, width: 1000, height: 800 };
        assert_eq!(centered(area, (400, 600)), Geometry { x: 400, y: 140, width: 400, height: 600 });
        assert_eq!(centered(area, (4000, 6000)), area);
    }
}
