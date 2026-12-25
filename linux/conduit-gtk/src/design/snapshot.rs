//! In-app PNG snapshots for design QA (`linux/scripts/design-shots.sh`). Off unless
//! `CONDUIT_SNAPSHOT_DIR` is set; never used in normal runs.
//!
//! Widgets are rendered with `gtk::WidgetPaintable` into a GSK node and rasterised by a private
//! `gsk::CairoRenderer`, so it works on any backend (Broadway, Wayland, X11) and never reads the
//! real screen. Translucent glass is composited over a fixed two-tone "desktop" gradient so the
//! window alpha is visible; `CONDUIT_SNAPSHOT_BACKDROP=none` keeps the alpha channel instead.
//!
//! * App: [`super::install`] calls [`run_app`], which walks every section through
//!   `Ctx::navigate` in light and dark, writes `app-<n>-<section>-<scheme>.png`, then quits.
//! * Gallery: [`super::gallery::run`] calls [`run_gallery`] (wide window, its full-height body,
//!   and a narrow window), then quits.
//!
//! Nothing here reads phone data: the harness runs the app in a sandboxed `HOME` with no pairing
//! and a stub `adb`, so app shots show the offline states.

use crate::ui::{Ctx, Section};
use adw::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Output directory; snapshots are on when this is set to an absolute path.
pub const ENV_DIR: &str = "CONDUIT_SNAPSHOT_DIR";
/// `none` disables the backdrop gradient.
pub const ENV_BACKDROP: &str = "CONDUIT_SNAPSHOT_BACKDROP";
/// Render scale (1 or 2; default 1).
pub const ENV_SCALE: &str = "CONDUIT_SNAPSHOT_SCALE";
/// Comma list of `light`, `dark` (default both).
pub const ENV_SCHEMES: &str = "CONDUIT_SNAPSHOT_SCHEMES";
/// Settle time after navigation or a scheme change before rendering.
const SETTLE: Duration = Duration::from_millis(900);
/// Wait before the first render after the window is shown.
const FIRST_FRAME: Duration = Duration::from_millis(2500);

/// The snapshot directory, when snapshots are requested.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os(ENV_DIR)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn scale() -> f32 {
    match std::env::var(ENV_SCALE).ok().as_deref().map(str::trim) {
        Some("2") => 2.0,
        _ => 1.0,
    }
}

/// The colour schemes to capture, parsed from [`ENV_SCHEMES`].
pub fn schemes(value: Option<&str>) -> Vec<(&'static str, adw::ColorScheme)> {
    let v = value.unwrap_or("light,dark");
    let mut out = Vec::new();
    for part in v.split(',').map(str::trim) {
        let s = match part {
            "light" => ("light", adw::ColorScheme::ForceLight),
            "dark" => ("dark", adw::ColorScheme::ForceDark),
            _ => continue,
        };
        if !out.iter().any(|(n, _)| *n == s.0) {
            out.push(s);
        }
    }
    if out.is_empty() {
        out.push(("light", adw::ColorScheme::ForceLight));
    }
    out
}

/// A file-name-safe slug.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Renders `widget` at its current allocation to `path` (PNG). `window_fill` paints under the
/// widget (for widgets that are not windows and so have no background of their own).
pub fn save(widget: &impl IsA<gtk::Widget>, path: &Path, window_fill: Option<gdk::RGBA>) -> Result<(), String> {
    // A toplevel's paintable renders empty; render its content over the glass window fill.
    if let Some(win) = widget.as_ref().downcast_ref::<gtk::Window>() {
        let content = win.first_child().ok_or_else(|| "window has no content".to_owned())?;
        return save(&content, path, window_fill.or_else(self::window_fill));
    }
    let w = widget.as_ref();
    let (width, height) = (w.width(), w.height());
    if width <= 0 || height <= 0 {
        return Err("widget has no allocation".to_owned());
    }
    let (fw, fh) = (width as f32, height as f32);
    let s = scale();
    let snap = gtk::Snapshot::new();
    snap.scale(s, s);
    let bounds = graphene::Rect::new(0.0, 0.0, fw, fh);
    let backdrop = !super::mac::enabled() && std::env::var(ENV_BACKDROP).map(|v| v != "none").unwrap_or(true);
    if backdrop {
        let dark = adw::StyleManager::default().is_dark();
        let (a, b) = if dark {
            (gdk::RGBA::new(0.12, 0.16, 0.30, 1.0), gdk::RGBA::new(0.32, 0.12, 0.26, 1.0))
        } else {
            (gdk::RGBA::new(0.80, 0.86, 0.98, 1.0), gdk::RGBA::new(0.98, 0.84, 0.86, 1.0))
        };
        snap.append_linear_gradient(
            &bounds,
            &graphene::Point::new(0.0, 0.0),
            &graphene::Point::new(fw, fh),
            &[gsk::ColorStop::new(0.0, a), gsk::ColorStop::new(1.0, b)],
        );
    }
    if let Some(fill) = window_fill {
        snap.append_color(&fill, &bounds);
    }
    // GTK draws nothing for a widget whose layout is still pending: report that instead of saving
    // the bare backdrop.
    let drawn = gtk::Snapshot::new();
    gtk::WidgetPaintable::new(Some(w)).snapshot(&drawn, f64::from(fw), f64::from(fh));
    let drawn = drawn.to_node().ok_or_else(|| NOT_DRAWN.to_owned())?;
    snap.append_node(&drawn);
    let node = snap.to_node().ok_or_else(|| "empty render".to_owned())?;
    let renderer = gsk::CairoRenderer::new();
    renderer.realize(None).map_err(|e| e.to_string())?;
    let viewport = graphene::Rect::new(0.0, 0.0, fw * s, fh * s);
    let texture = renderer.render_texture(&node, Some(&viewport));
    renderer.unrealize();
    texture.save_to_png(path).map_err(|e| e.to_string())
}

/// Snapshot runs freeze motion so every frame is the settled end state (and Broadway, which has
/// no browser attached, need not drive animation frames).
pub fn freeze_motion() {
    if let Some(s) = gtk::Settings::default() {
        s.set_gtk_enable_animations(false);
    }
}

/// [`save`] found nothing to draw: the widget's layout is not finished yet.
const NOT_DRAWN: &str = "the widget has not been drawn yet";

/// [`save_logged`] for a page that was just opened: waits (2 s at most) until it is drawn.
async fn save_when_drawn(widget: &impl IsA<gtk::Widget>, dir: &Path, name: &str) {
    let path = dir.join(format!("{name}.png"));
    for tries in 0..20 {
        match save(widget, &path, None) {
            Ok(()) => {
                log::info!("snapshot: wrote {name}.png after {tries} retries");
                return;
            }
            Err(e) if e == NOT_DRAWN => glib::timeout_future(std::time::Duration::from_millis(100)).await,
            Err(e) => {
                log::warn!("snapshot: {name}.png failed: {e}");
                return;
            }
        }
    }
    log::warn!("snapshot: {name}.png failed: {NOT_DRAWN}");
}

fn save_logged(widget: &impl IsA<gtk::Widget>, dir: &Path, name: &str, fill: Option<gdk::RGBA>) {
    log::info!(
        "snapshot: {name} {}x{} mapped {}",
        widget.as_ref().width(),
        widget.as_ref().height(),
        widget.as_ref().is_mapped()
    );
    let path = dir.join(format!("{name}.png"));
    match save(widget, &path, fill) {
        Ok(()) => log::info!("snapshot: wrote {name}.png"),
        Err(e) => log::warn!("snapshot: {name}.png failed: {e}"),
    }
}

/// The glass window colour from the design store (for widgets rendered without their window).
fn window_fill() -> Option<gdk::RGBA> {
    let t = super::store()?.tokens();
    let c = t.window;
    Some(gdk::RGBA::new(c.rgb.r as f32, c.rgb.g as f32, c.rgb.b as f32, c.a as f32))
}

/// The first descendant (depth-first) whose widget name is `name`.
pub fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_named(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn quit() {
    if let Some(app) = gtk::gio::Application::default() {
        app.quit();
    }
}

/// Window sizes captured: the wide default and a narrow one.
pub const SIZES: [(i32, i32); 2] = [(1280, 820), (760, 700)];
/// Those of the new look's pictures.
const MAC_SIZES: [(i32, i32); 3] = [(1280, 820), (716, 822), (1536, 864)];
/// Comma list of page ids (`home,settings`); all when unset.
pub const ENV_PAGES: &str = "CONDUIT_SNAPSHOT_PAGES";
/// Comma list of sizes (`1280x820`).
pub const ENV_SIZES: &str = "CONDUIT_SNAPSHOT_SIZES";

/// The sizes to capture.
fn sizes(value: Option<&str>, mac: bool) -> Vec<(i32, i32)> {
    let parse = |p: &str| p.trim().split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    let asked: Vec<(i32, i32)> = value.unwrap_or("").split(',').filter_map(parse).filter(|(w, h)| (200..5000).contains(w) && (200..5000).contains(h)).collect();
    match (asked.is_empty(), mac) {
        (false, _) => asked,
        (true, true) => MAC_SIZES.to_vec(),
        (true, false) => SIZES.to_vec(),
    }
}

/// The pages to capture, in their order.
fn pages(value: Option<&str>, mac: bool) -> Vec<Section> {
    let all: Vec<Section> =
        if mac { Section::second_look().collect() } else { Section::ALL.into_iter().chain([Section::Settings]).collect() };
    let ids: Vec<&str> = value.unwrap_or("").split(',').map(str::trim).filter(|i| !i.is_empty()).collect();
    all.into_iter().filter(|s| ids.is_empty() || ids.contains(&s.id())).collect()
}

/// Resizes a toplevel for the next capture: hide, set the default size, present again.
/// A size request is used as well because GTK clamps a default size to the monitor (Broadway's
/// virtual monitor is 1024 x 768), while a request is honoured.
fn resize(win: &impl IsA<gtk::Window>, w: i32, h: i32) {
    let win = win.as_ref();
    win.set_visible(false);
    win.set_size_request(w, h);
    win.set_default_size(w, h);
    win.present();
}

type Scene = (Section, &'static str, std::rc::Rc<dyn Fn()>);
thread_local!(static SCENES: std::cell::RefCell<Vec<Scene>> = const { std::cell::RefCell::new(Vec::new()) });

/// A state of a page to capture as well, after the page as it opens: `f` brings it about. They run in
/// the order they were added, at every size, so the last one should put the page back. Only for
/// runs with [`ENV_DIR`] and sample content.
pub fn scene(section: Section, name: &'static str, f: impl Fn() + 'static) {
    if dir().is_some() {
        SCENES.with(|s| s.borrow_mut().push((section, name, std::rc::Rc::new(f))));
    }
}

/// App mode: every section at each size in every requested scheme, then quit. No-op unless
/// [`ENV_DIR`] is set.
pub fn run_app(ctx: &Ctx) {
    let Some(dir) = dir() else { return };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("snapshot: cannot create the output directory: {e}");
        return;
    }
    freeze_motion();
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        glib::timeout_future(FIRST_FRAME).await;
        let win = match ctx.window() {
            Some(w) => w,
            None => {
                log::warn!("snapshot: the main window was not built");
                quit();
                return;
            }
        };
        // The theme store owns the colour scheme in the app: switch its appearance (the
        // harness runs with a throwaway settings directory).
        let theme = crate::theme::install(&ctx);
        for (scheme, cs) in schemes(std::env::var(ENV_SCHEMES).ok().as_deref()) {
            theme.set_appearance(if cs == adw::ColorScheme::ForceDark {
                crate::theme::store::Appearance::Dark
            } else {
                crate::theme::store::Appearance::Light
            });
            let mac = super::mac::enabled();
            let var = |n: &str| std::env::var(n).ok();
            for (w, h) in sizes(var(ENV_SIZES).as_deref(), mac) {
                resize(&win, w, h);
                glib::timeout_future(SETTLE).await;
                for s in pages(var(ENV_PAGES).as_deref(), mac) {
                    ctx.navigate(s);
                    glib::timeout_future(SETTLE).await;
                    // A window of its own, in its own size.
                    if let Some(own) = (s == Section::Settings && !mac).then(crate::ui::settings_window::existing).flatten() {
                        save_when_drawn(&own, &dir, &format!("app-settings-{w}x{h}-{scheme}")).await;
                        own.close();
                        continue;
                    }
                    save_when_drawn(&win, &dir, &format!("app-{}-{}-{w}x{h}-{scheme}", s.index() + 1, slug(s.id()))).await;
                    let scenes: Vec<Scene> = SCENES.with(|v| v.borrow().iter().filter(|(of, _, _)| *of == s).cloned().collect());
                    for (_, name, f) in scenes {
                        f();
                        glib::timeout_future(SETTLE).await;
                        // A dialog over a page that stands still needs a few frames more, and a display nobody
                        // looks at draws about one a second.
                        for _ in 0..if win.visible_dialog().is_some() { 3 } else { 0 } {
                            win.queue_draw();
                            glib::timeout_future(SETTLE).await;
                        }
                        save_when_drawn(&win, &dir, &format!("app-{}-{}-{name}-{w}x{h}-{scheme}", s.index() + 1, slug(s.id()))).await;
                    }
                }
                // Parts that lie over the page: `sidebar` (the other way round than it is), `commands`.
                let extra = |n: &str| mac && var(ENV_PAGES).is_none_or(|v| v.split(',').any(|p| p.trim() == n));
                for (name, open, close) in [
                    ("sidebar", "win.toggle-sidebar", "win.toggle-sidebar"),
                    ("commands", "win.open-commands", "win.close-commands"),
                ] {
                    if !extra(name) {
                        continue;
                    }
                    let _ = WidgetExt::activate_action(&win, open, None);
                    glib::timeout_future(SETTLE).await;
                    save_when_drawn(&win, &dir, &format!("app-{name}-{w}x{h}-{scheme}")).await;
                    let _ = WidgetExt::activate_action(&win, close, None);
                    glib::timeout_future(SETTLE).await;
                }
            }
        }
        quit();
    });
}

/// Gallery mode: for each size, the window scrolled to every gallery section, plus the
/// command bar open; then quit.
pub fn run_gallery(_app: &adw::Application, win: adw::ApplicationWindow) {
    let Some(dir) = dir() else { return };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("snapshot: cannot create the output directory: {e}");
        return;
    }
    glib::spawn_future_local(async move {
        // The first frames (fonts, CSS, layout, the backdrop worker) land well after activate.
        glib::timeout_future(FIRST_FRAME).await;
        let sm = adw::StyleManager::default();
        if let Some(s) = super::store() {
            log::info!("snapshot: glass level {:?} ({})", s.level(), s.explanation());
        }
        for (scheme, cs) in schemes(std::env::var(ENV_SCHEMES).ok().as_deref()) {
            sm.set_color_scheme(cs);
            for (w, h) in SIZES {
                resize(&win, w, h);
                glib::timeout_future(SETTLE).await;
                let body = find_named(win.upcast_ref(), super::gallery::BODY_NAME);
                let scroll = body
                    .as_ref()
                    .and_then(|b| b.ancestor(gtk::ScrolledWindow::static_type()))
                    .and_then(|s| s.downcast::<gtk::ScrolledWindow>().ok());
                for name in super::gallery::SECTIONS {
                    if let (Some(b), Some(sc)) = (body.as_ref().and_then(|b| b.downcast_ref::<gtk::Box>()), scroll.as_ref()) {
                        super::gallery::scroll_to(sc, b, name);
                    }
                    glib::timeout_future(SETTLE).await;
                    let short = name.trim_start_matches("cg-gallery-");
                    save_logged(&win, &dir, &format!("gallery-{short}-{w}x{h}-{scheme}"), None);
                }
                if let (Some(b), Some(sc)) = (body.as_ref().and_then(|b| b.downcast_ref::<gtk::Box>()), scroll.as_ref()) {
                    super::gallery::scroll_to(sc, b, super::gallery::SECTIONS[0]);
                }
                let _ = WidgetExt::activate_action(&win, "win.open-commands", None);
                glib::timeout_future(SETTLE).await;
                save_logged(&win, &dir, &format!("gallery-commands-{w}x{h}-{scheme}"), None);
                let _ = WidgetExt::activate_action(&win, "win.close-commands", None);
                glib::timeout_future(SETTLE).await;
            }
        }
        quit();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("Mirror & Camera"), "mirror-camera");
        assert_eq!(slug("home"), "home");
        assert_eq!(slug("  A--b "), "a-b");
    }

    #[test]
    fn a_run_can_be_limited() {
        assert_eq!(sizes(Some("716x822, 9x9,x"), true), [(716, 822)]);
        assert_eq!(sizes(None, true).len(), 3);
        assert_eq!(sizes(None, false), SIZES);
        assert_eq!(pages(Some("settings,home"), true), [Section::Home, Section::Settings]);
        assert_eq!(pages(None, true).len(), 10);
        assert_eq!(pages(None, false).len(), 7);
    }

    #[test]
    fn scheme_parsing() {
        assert_eq!(schemes(None).len(), 2);
        assert_eq!(schemes(Some("dark")).first().map(|s| s.0), Some("dark"));
        assert_eq!(schemes(Some("dark,dark,bogus")).len(), 1);
        assert_eq!(schemes(Some("")).first().map(|s| s.0), Some("light"));
    }
}
