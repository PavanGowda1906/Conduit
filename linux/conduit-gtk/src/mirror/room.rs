//! Room for the pane: a floating main window grows by the pane when it opens and gives the space back
//! when it closes; the phone's own window turns with the phone. Tiled, maximized and full-screen
//! windows are never touched, nor is one the user has resized in the meantime.

use crate::scrcpy_ui::floating;
use crate::ui::Ctx;
use adw::prelude::*;
use conduit_platform::hyprland::{pin_request, Dispatch, Geometry, HyprWindow, Hyprland};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The window before and after it grew.
type Grown = (Geometry, Geometry);

#[derive(Default)]
pub struct Room {
    want: Cell<Option<i32>>,
    /// `Some(None)`: asked for, but the window could not or need not grow.
    have: RefCell<Option<Option<Grown>>>,
    busy: Cell<bool>,
}

/// `win` wider by `extra`, moved left as far as it takes to stay in `area`.
fn wider(win: Geometry, area: Geometry, extra: i32) -> Geometry {
    let width = (win.width + extra.max(0)).min(area.width).max(win.width);
    let x = win.x.min(area.x + area.width - width).max(area.x.min(win.x));
    Geometry { x, width, ..win }
}

/// `win` for a picture of another aspect: the same long side and centre, inside `area`.
fn turned(win: Geometry, area: Geometry, aspect: f64) -> Geometry {
    let aspect = if aspect.is_finite() && aspect > 0.05 { aspect } else { 0.45 };
    let long = f64::from(win.width.max(win.height));
    let (w, h) = if aspect < 1.0 { (long * aspect, long) } else { (long, long / aspect) };
    let k = (f64::from(area.width) / w).min(f64::from(area.height) / h).min(1.0);
    let (width, height) = ((w * k).round() as i32, (h * k).round() as i32);
    let within = |v: i32, from: i32, room: i32| v.min(from + room).max(from);
    Geometry {
        x: within(win.x + (win.width - width) / 2, area.x, area.width - width),
        y: within(win.y + (win.height - height) / 2, area.y, area.height - height),
        width,
        height,
    }
}

/// Gives this process's floating window that `is` picks a new place. `None`: left alone.
async fn place(
    is: impl Fn(&HyprWindow) -> bool,
    to: impl FnOnce(Geometry, Geometry) -> Option<Geometry>,
) -> Option<Grown> {
    let hypr = Hyprland::connect().await.ok()?;
    let me = i64::from(std::process::id());
    let w = hypr.clients().await.ok()?.into_iter().find(|w| w.pid == me && w.mapped && !w.hidden && is(w))?;
    if !w.floating || w.fullscreen {
        return None;
    }
    let area = hypr.monitors().await.ok()?.iter().find(|m| m.id == w.monitor)?.usable_area();
    let new = to(w.geometry, area).filter(|g| *g != w.geometry)?;
    hypr.dispatch_batch(&Dispatch::place(&w.address, new, false)).await.ok()?;
    Some((w.geometry, new))
}

/// The main window: its title has the section first, so it is not one of the "Conduit · ..." ones.
fn is_main(w: &HyprWindow) -> bool {
    w.conduit_title.as_deref().is_none_or(|t| t == "Conduit")
}

fn may_resize(w: &gtk::Window) -> bool {
    use gtk::gdk::ToplevelState as S;
    let state = w.surface().and_downcast::<gtk::gdk::Toplevel>().map(|t| t.state());
    state.is_some_and(|s| !s.intersects(S::TILED | S::MAXIMIZED | S::FULLSCREEN))
}

impl Room {
    /// The pane beside the pages needs this many pixels (`None`: it is closed).
    pub fn want(self: &Rc<Self>, ctx: &Ctx, extra: Option<i32>) {
        // The screenshots set the size themselves.
        if cfg!(feature = "demo") {
            return;
        }
        self.want.set(extra);
        self.step(ctx);
    }

    fn step(self: &Rc<Self>, ctx: &Ctx) {
        if self.busy.get() {
            return;
        }
        let have = self.have.borrow().is_some();
        match self.want.get() {
            Some(extra) if !have => {
                if !floating::is_hyprland() {
                    let grown = ctx.window().map(|w| w.upcast::<gtk::Window>()).filter(may_resize).map(|w| {
                        let old = Geometry { x: 0, y: 0, width: w.width(), height: w.height() };
                        let screen = floating::monitor_area(Some(w.upcast_ref()));
                        let area = Geometry { x: 0, y: 0, width: screen.0, height: screen.1 };
                        let new = wider(old, area, extra);
                        w.set_default_size(new.width, new.height);
                        (old, new)
                    });
                    self.have.replace(Some(grown));
                    return;
                }
                self.busy.set(true);
                let (me, c) = (Rc::clone(self), ctx.clone());
                ctx.hub.spawn(place(is_main, move |g, area| Some(wider(g, area, extra))), move |grown| {
                    me.have.replace(Some(grown));
                    me.busy.set(false);
                    me.step(&c);
                });
            }
            None if have => {
                let Some((old, new)) = self.have.take().flatten() else { return };
                if !floating::is_hyprland() {
                    let w = ctx.window().map(|w| w.upcast::<gtk::Window>());
                    if let Some(w) = w.filter(|w| may_resize(w) && (w.width() - new.width).abs() <= 2) {
                        w.set_default_size(old.width, w.height());
                    }
                    return;
                }
                self.busy.set(true);
                let (me, c) = (Rc::clone(self), ctx.clone());
                let back = move |g: Geometry, _: Geometry| {
                    // Resized by the user: it stays. Moved: it goes on from there.
                    let same = (g.width - new.width).abs() <= 2;
                    same.then(|| Geometry { x: g.x + old.x - new.x, width: old.width, ..g })
                };
                ctx.hub.spawn(place(is_main, back), move |_| {
                    me.busy.set(false);
                    me.step(&c);
                });
            }
            _ => {}
        }
    }
}

/// The phone was turned: its own window follows.
pub fn turn_window(ctx: &Ctx, w: &adw::Window, title: &'static str, aspect: f64) {
    if floating::is_hyprland() {
        let is = move |w: &HyprWindow| w.conduit_title.as_deref() == Some(title);
        ctx.hub.spawn(place(is, move |g, area| Some(turned(g, area, aspect))), |_| {});
    } else if may_resize(w.upcast_ref()) {
        let screen = floating::monitor_area(Some(w.upcast_ref()));
        let area = Geometry { x: 0, y: 0, width: screen.0, height: screen.1 };
        let g = turned(Geometry { x: 0, y: 0, width: w.width(), height: w.height() }, area, aspect);
        w.set_default_size(g.width, g.height);
    }
}

/// The phone's own window, or scrcpy's, stays above the others. Only Hyprland can be asked for that.
pub fn keep_on_top(ctx: &Ctx, title: &'static str, pid: u32) {
    ctx.hub.spawn(
        async move {
            let Ok(hypr) = Hyprland::connect().await else { return };
            let owner = i64::from(pid);
            let is = |w: &HyprWindow| w.pid == owner && w.mapped && w.floating && w.conduit_title.as_deref() == Some(title);
            if let Some(w) = hypr.clients().await.ok().and_then(|l| l.into_iter().find(is)) {
                let _ = hypr.request(&pin_request(&w.address, hypr.syntax())).await;
            }
        },
        |()| {},
    );
}

/// Whether [`keep_on_top`] can work here (the Settings page says so).
#[allow(dead_code)]
pub fn can_keep_on_top() -> bool {
    floating::is_hyprland()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Geometry = Geometry { x: 0, y: 30, width: 1536, height: 834 };

    #[test]
    fn a_window_grows_to_the_right_and_stays_on_the_monitor() {
        let w = Geometry { x: 100, y: 60, width: 900, height: 700 };
        assert_eq!(wider(w, AREA, 380), Geometry { width: 1280, ..w });
        assert_eq!(wider(Geometry { x: 500, ..w }, AREA, 380), Geometry { x: 256, width: 1280, ..w });
        assert_eq!(wider(w, AREA, 5000), Geometry { x: 0, width: 1536, ..w });
        // Already wider than the monitor: nothing to gain.
        let huge = Geometry { x: -100, width: 1800, ..w };
        assert_eq!(wider(huge, AREA, 380), huge);
    }

    #[test]
    fn a_turned_phone_keeps_its_size_and_place() {
        let w = Geometry { x: 600, y: 100, width: 324, height: 720 };
        let t = turned(w, AREA, 1.0 / 0.45);
        assert_eq!((t.width, t.height), (720, 324));
        assert_eq!((t.x, t.y), (402, 298));
        let back = turned(t, AREA, 0.45);
        assert_eq!((back.width, back.height), (324, 720));
        // At the edge it stays on the monitor.
        let edge = turned(Geometry { x: 1200, ..w }, AREA, 2.0);
        assert!(edge.x + edge.width <= 1536 && edge.y >= 30);
        assert!(turned(w, AREA, f64::NAN).width > 0);
    }
}
