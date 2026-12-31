//! The phone in the app: a pane beside the pages, exactly as wide as the picture at the window's full
//! height, with one slim bar of controls. The widgets are driven by a model and know nothing else.
//!
//! | File | Contents |
//! |---|---|
//! | `model.rs` | [`StageModel`] (all state), [`StageActions`] (all callbacks) |
//! | `stage.rs` | [`Stage`]: the widget; follows the model, routes input, opens popovers |
//! | `layout.rs` | where everything goes, and the full-screen auto-hide (pure, tested) |
//! | `screen.rs` | draws the phone body, the picture and the outline |
//! | `rail.rs` | the control rail and the shortcuts |
//! | `info.rs` | the words, the mode switch and the chips |
//! | `quality.rs`, `popovers.rs` | quality; connection, webcam, more |
//! | `input_map.rs` | pointer to phone coordinates (pure, tested) |
//! | `demo.rs` | labelled screenshots (cargo feature `demo`) |
//!
//! ```text
//! dock.rs        shares the window between the pages and the pane
//! room.rs        makes a floating window wider for the pane
//! page.rs        the pane: stage, own window, full screen, drops, keys
//! hub.rs         the Mirror & Camera page: its cards, what to know first, where to scroll
//! cards.rs       the screen's and the camera's card: start and settings
//! parts.rs       what the cards are made of (PC Mode's too)
//! no_adb.rs      the button that starts the basic view by hand
//! game_row.rs    Game Mode among the screen's switches
//! last_take.rs   the last camera recording: Open, Reveal
//! shaped_camera.rs  the camera in a chosen shape, over adb
//! physical.rs    how the phone is held while the camera runs
//! panel.rs       the phone's own panel: off, confirmed, lit again
//! double_tap.rs  a double-tap on the phone's home switches only that
//! front.rs       whether the phone shows its home screen, something else, or sleeps
//! controller.rs  what runs: picks the source, follows every change, builds the model
//! env.rs         the app behind it: routes, settings, files; the basic view
//! ```
//!
//! The widgets follow the model:
//! * The model is the truth. A toggle changes when the model says so, not when it is pressed.
//! * `Phase` belongs to the shown [`StageMode`]. When `mode` is asked for, set the other mode's
//!   phase and picture along with it.
//! * On a dropped link set `Phase::Reconnecting` and leave the picture: it stays, dimmed.
//! * Full screen: on `Control::FullScreen` make the *window* full screen, hide its chrome and set
//!   `toggles.full_screen`. The stage then drops everything but the picture; the rail hides by
//!   itself and comes back when the pointer nears it.
//! * Unknown numbers are `None`, never 0.

pub(crate) mod captures;
pub mod at_open;
pub mod broken;
mod cards;
mod controller;
mod dark_panels;
mod double_tap;
#[cfg(feature = "demo")]
pub mod demo;
pub mod dock;
mod env;
mod front;
mod game_row;
mod hub;
mod info;
pub(crate) mod last_take;
mod mac;
pub mod input_map;
pub mod layout;
pub mod model;
mod no_adb;
mod page;
mod panel;
pub(crate) mod parts;
// The shell and the Settings page of the new look call these; the old look has no caller.
#[allow(dead_code)]
mod physical;
pub mod place;
pub mod popovers;
pub mod quality;
pub mod rail;
mod room;
pub use room::keep_on_top;
pub mod screen;
mod shaped_camera;
pub mod stage;
mod window_rows;

pub use model::{Control, Phase, StageMode};
pub use hub::{build, show_part};
pub use stage::Stage;

use controller::Controller;
use double_tap::{AdbPhone, DoubleTap};
use crate::scrcpy_ui::{self, Scrcpy};
use crate::ui::Ctx;
use conduit_scrcpy::SessionKey;
use env::{AppEnv, AppTunnel};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use gtk::prelude::*;

/// The app's one mirror: it runs with or without its page.
#[derive(Clone)]
struct Mirror {
    env: Rc<AppEnv>,
    scrcpy: Rc<Scrcpy>,
    controller: Rc<Controller>,
    double_tap: Rc<DoubleTap>,
    /// `None` in a demo.
    tunnel: Option<Rc<AppTunnel>>,
}

thread_local!(static MIRROR: RefCell<Option<Mirror>> = const { RefCell::new(None) });

fn existing() -> Option<Mirror> {
    MIRROR.with(|m| m.borrow().clone())
}

fn get(ctx: &Ctx) -> Mirror {
    if let Some(m) = existing() {
        return m;
    }
    let scrcpy = scrcpy_ui::get(ctx);
    let video = scrcpy.wireless_video();
    let env = AppEnv::new(ctx, &scrcpy);
    #[cfg(feature = "demo")]
    let sample = demo::parts(&env, ctx);
    #[cfg(not(feature = "demo"))]
    let sample = None;
    let (controller, tunnel) = match sample {
        Some((e, t, s)) => (Controller::new(e, t, s), None),
        None => {
            let t = AppTunnel::new(ctx, Rc::clone(&video), Rc::clone(env.physical()));
            (Controller::new(env.clone(), t.clone(), crate::embed::Session::new(ctx)), Some(t))
        }
    };
    // Whatever changed, the controller looks again once the main loop is idle: the caller may be in
    // the middle of its change.
    let pending = Rc::new(Cell::new(false));
    let follow = {
        let (weak, env) = (Rc::downgrade(&controller), Rc::downgrade(&env));
        move || {
            if pending.replace(true) {
                return;
            }
            let (weak, env, pending) = (weak.clone(), env.clone(), Rc::clone(&pending));
            glib::idle_add_local_once(move || {
                pending.set(false);
                if let Some(e) = env.upgrade() {
                    e.follow_phone();
                }
                if let Some(c) = weak.upgrade() {
                    c.follow();
                }
            });
        }
    };
    scrcpy.changed.add(follow.clone());
    video.connect_changed(follow.clone());
    ctx.state.listen(move |_, _| follow());
    // The tray, Home and the shortcuts ask `Scrcpy::mirror_running`.
    let running = Cell::new((false, false));
    let (weak, s) = (Rc::downgrade(&controller), Rc::clone(&scrcpy));
    controller.connect_changed(move || {
        let on = weak.upgrade().map_or((false, false), |c| (c.screen_running(), c.records_screen()));
        if running.replace(on) != on {
            let s = Rc::clone(&s);
            glib::idle_add_local_once(move || s.changed.emit());
        }
    });
    let double_tap =
        DoubleTap::new(Rc::clone(controller.panel()), Rc::clone(controller.session()), AdbPhone::new(ctx, &scrcpy));
    let say = ctx.clone();
    double_tap.set_say(move |text| {
        let nobody_can_look = text == conduit_scrcpy::front::HIDDEN && broken::is_on(&say) == Some(true);
        say.toast(if nobody_can_look { broken::HIDDEN } else { text });
    });
    let m = Mirror { env, scrcpy, controller, double_tap, tunnel };
    MIRROR.with(|slot| *slot.borrow_mut() = Some(m.clone()));
    page::install(ctx, &m);
    m
}

/// The phone's screen is shown or on its way (in the app, or in a scrcpy window it opened).
pub fn is_screen_running() -> bool {
    existing().is_some_and(|m| m.controller.screen_running())
}

/// It was asked for and shows no picture yet.
pub fn is_screen_opening() -> bool {
    existing().is_some_and(|m| m.controller.mode() == StageMode::Screen && m.controller.phase() == Phase::Starting)
}

/// The phone's screen is being recorded, on whatever page the user is.
pub fn is_recording_screen() -> bool {
    existing().is_some_and(|m| m.controller.records_screen())
}

/// Records the phone's screen, or ends that: the tray, the shortcut and the command search.
pub fn toggle_screen_recording(ctx: &Ctx) {
    let m = get(ctx);
    let runs = m.controller.screen_running();
    match m.controller.toggle_screen_recording() {
        Ok(()) if !runs && m.controller.screen_running() => present(ctx),
        Ok(()) => {}
        Err(why) => ctx.toast(&why),
    }
}

/// A shortcut for the button `c` beside the phone's picture. `None`: Conduit's own mirror does not run, or can't do
/// that, so the phone's own screen is meant. Flex Display shows another display than that one.
pub fn press_on_mirror(c: Control) -> Option<Result<(), String>> {
    let m = existing().filter(|m| m.controller.screen_running() && m.controller.mode() == StageMode::Screen)?;
    let other_display = m.controller.model().flexible;
    if c == Control::Screenshot && !other_display {
        // The phone's own is sharper than a picture of the stream.
        return None;
    }
    let pressed = press(c);
    (pressed.is_ok() || other_display).then_some(pressed)
}

// ---- The camera in a chosen shape ---------------------------------------------------------------------

/// The camera in the app that runs in a chosen shape.
pub fn shaped_camera() -> Option<Rc<shaped_camera::ShapedCamera>> {
    let t = existing()?.tunnel?;
    let on = t.shaped().is_on();
    on.then(|| Rc::clone(t.shaped()))
}

pub fn shaped_camera_on() -> bool {
    shaped_camera().is_some()
}

/// The angle for a camera that starts now, so its picture is upright the way the phone is held as far as that is
/// known, else held upright.
pub fn camera_angle(front: bool) -> u16 {
    let (sensors, held) = existing().and_then(|m| m.tunnel).map_or((None, 0), |t| t.how_it_is_held());
    physical::capture_angle(front, sensors, held)
}

/// The phone's lens when it has just one: `true` is the front one.
pub fn only_lens() -> Option<bool> {
    existing()?.tunnel?.only_lens()
}

/// Why a shape can't be had in the app now.
fn why_no_shape() -> Option<String> {
    existing()?.tunnel?.why_no_shape()
}

/// Why a recording of the camera in the app has no sound.
fn why_silent() -> Option<String> {
    existing()?.tunnel?.why_silent()
}

/// One camera makes room for the other: nothing can be recorded for a moment.
pub fn camera_changes_over() -> bool {
    existing().and_then(|m| m.tunnel).is_some_and(|t| t.is_handing())
}

/// Records the phone app's camera with the phone's microphone, which takes the one over adb. False: it can't be had,
/// or isn't wanted.
pub fn record_with_sound() -> bool {
    existing().and_then(|m| m.tunnel).is_some_and(|t| t.record_with_sound())
}

/// The camera's saved settings changed. True: the shaped camera has them, no other one runs.
pub fn camera_settings_changed() -> bool {
    existing().and_then(|m| m.tunnel).is_some_and(|t| t.camera_settings_changed())
}

/// The shape changed, or whether the camera is a webcam.
pub fn camera_shape_changed() {
    if let Some(t) = existing().and_then(|m| m.tunnel) {
        t.camera_shape_changed();
    }
}

/// The page Phone of the new look.
pub fn phone_page(ctx: &Ctx) -> Rc<crate::design::mac::Page> {
    get(ctx);
    mac::phone::build(ctx)
}

/// The page Camera of the new look.
pub fn camera_page(ctx: &Ctx) -> Rc<crate::design::mac::Page> {
    get(ctx);
    mac::camera::build(ctx)
}

// ---- The phone beside the pages: what the window around it needs ------------------------------------

/// The phone's pane is open beside the pages (not in its own window).
#[allow(dead_code)]
pub fn pane_open() -> bool {
    page::existing().is_some_and(|p| p.is_open())
}

/// The toolbar button: shows the phone beside this page, or hides it, which also ends the mirror.
#[allow(dead_code)]
pub fn toggle_pane(ctx: &Ctx) {
    get(ctx);
    if let Some(p) = page::existing() {
        p.toggle();
    }
}

/// `f` runs whenever the pane opens or closes, for the life of the app.
#[allow(dead_code)]
pub fn connect_pane_changed(ctx: &Ctx, f: impl Fn(bool) + 'static) {
    get(ctx);
    if let Some(p) = page::existing() {
        p.connect_open_changed(f);
    }
}

/// The window shows another page. Call it on every change, first with the page the app starts on.
/// `"camera"` starts the camera where other pages start the screen.
#[allow(dead_code)]
pub fn page_shown(ctx: &Ctx, page_key: &str) {
    get(ctx);
    if let Some(p) = page::existing() {
        p.page_shown(page_key);
    }
}

/// Finishes every recording made in the app. For `GApplication::shutdown`: it needs no main loop, and
/// without it a running MP4 would have no index and could not be played.
pub fn finish_recordings() -> impl std::future::Future<Output = ()> + Send + 'static {
    let screen = MIRROR.with(|m| m.borrow().as_ref().and_then(|m| m.controller.recording_for_quit()));
    let basic = crate::wireless_video::existing().and_then(|v| v.recording_for_quit());
    let shaped = existing().and_then(|m| m.tunnel).and_then(|t| t.shaped().recording_for_quit());
    async move {
        let files = [screen, basic, shaped].into_iter().flatten().map(|r| tokio::task::spawn_blocking(move || r.finish()));
        for f in files.collect::<Vec<_>>() {
            if f.await.is_err() {
                log::warn!("a recording could not be finished");
            }
        }
    }
}

/// Brings the window to the front, on whatever page it is; the phone's pane is beside them all.
fn present(ctx: &Ctx) {
    if ctx.window().is_none_or(|w| !w.is_visible()) {
        ctx.app.activate();
    }
    if let Some(w) = ctx.window() {
        w.present();
    }
}

/// Starts or stops the phone's screen: the tray, Home, the command bar and the shortcut.
pub fn toggle_screen(ctx: &Ctx) {
    use controller::Env;
    let m = get(ctx);
    if m.controller.screen_running() {
        return m.controller.stop_screen();
    }
    if m.scrcpy.is_running(&SessionKey::Screen) {
        return m.scrcpy.stop(SessionKey::Screen);
    }
    if !(m.env.prefers_external() && m.env.blocker().is_none()) {
        present(ctx);
    }
    m.controller.start(StageMode::Screen);
}

/// Starts or stops the camera in the app.
pub fn toggle_camera(ctx: &Ctx) {
    let m = get(ctx);
    if m.controller.mode() == StageMode::Camera && m.controller.phase().is_running() {
        return m.controller.stop();
    }
    present(ctx);
    m.controller.start(StageMode::Camera);
}

/// Starts the camera in the app and records as soon as it streams.
pub fn record_camera(ctx: &Ctx) {
    let tunnel = get(ctx).tunnel;
    if let Some(t) = &tunnel {
        t.want_sound();
    }
    toggle_camera(ctx);
    if let Some(c) = shaped_camera() {
        return c.record_when_live();
    }
    if let Some(t) = &tunnel {
        t.forget_sound();
    }
    let v = crate::wireless_video::get(ctx);
    if v.is_active(conduit_ffi::WirelessStreamKind::Camera) {
        v.record_when_live();
    }
}

pub fn stop_screen() {
    if let Some(m) = existing() {
        m.controller.stop_screen();
    }
}

/// Presses the button of `c` beside the phone's picture, or says why it can't be pressed now.
pub fn press(c: Control) -> Result<(), String> {
    let Some(m) = existing() else { return Err("Nothing is mirrored right now.".into()) };
    let model = m.controller.model();
    let here = rail::items(model.mode).contains(&rail::Item::Button(c));
    if here && model.enabled(c) {
        m.controller.press(c);
        return Ok(());
    }
    Err(match model.caps.why_blocked(c) {
        Some(why) => why.to_owned(),
        None if m.scrcpy.is_running(&SessionKey::Screen) => "The phone's screen is open in a separate window, which can't do this.".into(),
        None => "There is no picture of the phone's screen right now.".into(),
    })
}

/// Switches the phone's panel through the running full view. False: it doesn't run.
pub fn toggle_screen_off() -> bool {
    existing().is_some_and(|m| m.controller.toggle_screen_off())
}

// ---- The phone's own panel --------------------------------------------------------------------------

/// The scrcpy window's part of what the full view reports by itself.
pub fn window_panel(ctx: &Ctx, news: crate::embed::PanelNews) {
    get(ctx).controller.panel().news(news);
}

/// The phone is in reach, maybe again: lights a panel that an earlier mirror left dark, and gives vivo's
/// double-tap back.
pub fn recover_panel(ctx: &Ctx) {
    if !env::dark_panels(ctx).is_empty() {
        get(ctx).controller.panel().recover_if_needed();
    }
    let held = !double_tap::held(&ctx.settings.borrow().extra).is_empty();
    if held {
        get(ctx).double_tap.recover();
    }
}

/// Lights a panel that the running mirror darkened; false when it did not.
pub fn light_if_dark() -> bool {
    existing().is_some_and(|m| m.controller.panel().light_if_dark())
}

/// For a phone that is being left: resolves once its dark panel is lit and its double-tap is back.
/// `None`: there is nothing to put right.
pub fn panel_lit() -> Option<impl std::future::Future<Output = ()> + 'static> {
    let m = existing()?;
    let (lit, tap) = (m.controller.panel().lit(), m.double_tap.given_back());
    (lit.is_some() || tap.is_some()).then_some(async move {
        let both = (futures_util::future::OptionFuture::from(lit), futures_util::future::OptionFuture::from(tap));
        futures_util::future::join(both.0, both.1).await;
    })
}

/// The longest the end of the app waits for the phone's screen.
const QUIT_LIGHT: std::time::Duration = std::time::Duration::from_secs(4);

/// A mirror that closes with the app leaves the phone lit; one that only sleeps is woken, and vivo's
/// double-tap is given back. For `GApplication::shutdown`, before any session ends: it blocks for four
/// seconds at most.
pub fn light_for_quit(ctx: &Ctx) {
    let Some(m) = existing() else { return };
    let (held, phone) = (m.double_tap.close(), m.controller.panel().close());
    let (Some(phone), Some(adb)) = (phone, ctx.adb()) else { return };
    let mut settings = ctx.settings.borrow().clone();
    let (mut dark, number) = (env::dark_panels(ctx), env::number_of(&crate::scrcpy_ui::get(ctx), &phone));
    let noted = dark.concerns(number.as_deref());
    let lit = ctx.hub.runtime().block_on(async move {
        let mut extra = settings.extra.clone();
        let light = conduit_scrcpy::screen_power::light(&adb, &phone, true);
        let light = tokio::time::timeout(QUIT_LIGHT, light);
        let give_back = async {
            let Some(held) = held else { return false };
            let work = double_tap::give_back_for_quit(&adb, &held, &mut extra);
            tokio::time::timeout(QUIT_LIGHT, work).await.unwrap_or(false)
        };
        let (lit, given_back) = tokio::join!(light, give_back);
        let lit = matches!(lit, Ok(Ok(())));
        // What did not happen stays on record, and the next start does it.
        if lit && noted {
            dark.set(number.as_deref(), false);
            dark.save(&mut extra);
        }
        if given_back || (lit && noted) {
            settings.extra = extra;
            let _ = tokio::task::spawn_blocking(move || settings.save()).await;
        }
        lit
    });
    log::info!("phone screen lit at quit: {lit}");
}

/// Material Symbols without a better place, checked against the bundled font.
pub(crate) struct Symbols {
    pub back: &'static str,
    pub home: &'static str,
    pub recents: &'static str,
    pub screen_off: &'static str,
    pub screenshot: &'static str,
}

pub(crate) const SYM: Symbols = Symbols {
    back: "arrow_back",
    home: "circle",
    recents: "crop_square",
    screen_off: "mobile_off",
    screenshot: "screenshot",
};

/// A symbol, or the closest Adwaita icon when the symbol font is missing.
pub(crate) fn glyph(name: &str, px: i32, filled: bool) -> gtk::Widget {
    if crate::design::fonts::status().symbols {
        return crate::design::icon(name, px, filled);
    }
    let fallback = match name {
        "arrow_back" => "go-previous-symbolic",
        "circle" => "media-record-symbolic",
        "crop_square" => "view-restore-symbolic",
        "volume_down" => "audio-volume-low-symbolic",
        "volume_up" => "audio-volume-high-symbolic",
        "mobile_off" => "display-brightness-symbolic",
        "screenshot" => "camera-photo-symbolic",
        "screen_rotation" | "rotate_right" => "object-rotate-right-symbolic",
        "radio_button_checked" => "media-record-symbolic",
        "stop_circle" => "media-playback-stop-symbolic",
        "open_in_new" | "select_window" => "window-new-symbolic",
        "sports_esports" => "input-gaming-symbolic",
        "fullscreen" => "view-fullscreen-symbolic",
        "fullscreen_exit" | "close_fullscreen" => "view-restore-symbolic",
        "more_horiz" => "view-more-horizontal-symbolic",
        "flashlight_off" | "light_mode" => "display-brightness-symbolic",
        "tune" => "preferences-system-symbolic",
        "refresh" => "view-refresh-symbolic",
        "expand_more" => "pan-down-symbolic",
        "expand_less" => "pan-up-symbolic",
        other => crate::design::icon::fallback_name(other),
    };
    gtk::Image::builder()
        .icon_name(fallback)
        .pixel_size(px)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
        .upcast()
}

/// Loads the stage's stylesheet once per process.
pub(crate) fn install_css() {
    use std::cell::Cell;
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.with(|d| d.replace(true)) {
        return;
    }
    let Some(display) = gtk::gdk::Display::default() else { return };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 3);
}

const CSS: &str = r#"
/* The phone's pane and the hint while files are dragged over it */
.cm-pane { background-color: alpha(black, 0.26); }
.cm-grip { margin-top: 4px; border-radius: 6px; background-color: alpha(white, 0.35); opacity: 0; }
.cm-pane:hover .cm-grip { opacity: 1; }
.cm-drop {
  margin: 24px;
  padding: 18px 22px;
  border-radius: 18px;
  color: white;
  background-color: alpha(black, 0.72);
}

.cm-tnum { font-feature-settings: "tnum"; }

/* Rail */
button.cm-rail-btn {
  min-width: 40px;
  min-height: 40px;
  padding: 0;
  border: none;
  border-radius: 999px;
  background: none;
  box-shadow: none;
  color: @cg_ink_body;
  transition: background-color 120ms ease-out, color 120ms ease-out;
}
button.cm-rail-btn:hover { background-color: alpha(@cg_ink, 0.09); color: @cg_ink_strong; }
button.cm-rail-btn:active { background-color: alpha(@cg_ink, 0.15); }
button.cm-rail-btn.on { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
button.cm-rail-btn.on:hover { background-color: @cg_accent_soft_hover; }
button.cm-rail-btn.rec { color: @cg_error; }
button.cm-rail-btn.rec.on { background-color: alpha(@cg_error, 0.20); color: @cg_error; }
button.cm-rail-btn.stop:hover { background-color: alpha(@cg_error, 0.18); color: @cg_error; }
button.cm-rail-btn:disabled { color: alpha(@cg_ink, 0.30); background: none; }
button.cm-rail-btn:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.cm-rail-div { background-color: alpha(@cg_ink, 0.14); }

/* Status dot */
.cm-dot { min-width: 7px; min-height: 7px; border-radius: 999px; background-color: @cg_ink_faint; }
.cm-dot.live { background-color: #45bd7f; }
.cm-dot.busy { background-color: #e0a03c; }
.cm-dot.problem { background-color: @cg_error; }
.cm-dot.rec { background-color: #ff5a4f; }

/* Chips and the improving step */
button.cm-chip {
  min-height: 36px;
  padding: 0 14px 0 11px;
  border: none;
  border-radius: 999px;
  background-image: none;
  background-color: alpha(@cg_ink, 0.075);
  box-shadow: none;
  color: @cg_ink;
  font-size: 13px;
  font-weight: 600;
  transition: background-color 120ms ease-out;
}
button.cm-chip:hover { background-color: alpha(@cg_ink, 0.13); }
button.cm-chip:active { background-color: alpha(@cg_ink, 0.17); }
button.cm-chip.on { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
button.cm-chip:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
button.cm-step {
  min-height: 28px;
  padding: 0;
  border: none;
  background: none;
  box-shadow: none;
  color: @cg_lens_accent;
  font-size: 12.5px;
  font-weight: 600;
}
button.cm-step:hover { text-decoration: underline; }
button.cm-step:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; border-radius: 6px; }

/* Over the picture */
.cm-on-picture, .cm-on-picture label { color: #eef2fa; }
.cm-zoom { padding: 4px; border-radius: 999px; background-color: rgba(10, 13, 20, 0.62); }
button.cm-zoom-stop {
  min-width: 40px;
  min-height: 34px;
  padding: 0 4px;
  border: none;
  border-radius: 999px;
  background: none;
  box-shadow: none;
  color: #d6dce8;
  font-size: 12.5px;
  font-weight: 600;
  font-feature-settings: "tnum";
}
button.cm-zoom-stop:hover { background-color: rgba(255, 255, 255, 0.12); }
button.cm-zoom-stop.on { background-color: rgba(255, 255, 255, 0.92); color: #10141d; }
button.cm-zoom-stop:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 1px; }
.cm-rec { padding: 7px 13px 7px 11px; border-radius: 999px; background-color: rgba(10, 13, 20, 0.62); color: #eef2fa; }

/* Popovers */
popover.cm-pop > contents {
  padding: 16px;
  border: none;
  border-radius: 24px;
  background-color: @cg_float;
  color: @cg_ink;
  box-shadow: inset 0 1px alpha(white, 0.12), 0 0 0 1px alpha(@cg_ink, 0.08), 0 18px 42px -10px @cg_shadow;
}
popover.cm-pop.cm-menu > contents { padding: 6px; border-radius: 20px; }
button.cm-option {
  min-height: 38px;
  padding: 7px 10px;
  border: none;
  border-radius: 14px;
  background: none;
  box-shadow: none;
  color: @cg_ink;
  transition: background-color 120ms ease-out;
}
button.cm-option:hover { background-color: alpha(@cg_ink, 0.07); }
button.cm-option.on { background-color: @cg_accent_soft; color: @cg_accent_soft_ink; }
button.cm-option:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
.cm-choices { padding: 3px; border-radius: 999px; background-color: alpha(@cg_ink, 0.07); }
button.cm-choice {
  min-height: 32px;
  padding: 0 6px;
  border: none;
  border-radius: 999px;
  background: none;
  box-shadow: none;
  color: @cg_ink_muted;
  font-size: 13px;
  font-weight: 600;
  font-feature-settings: "tnum";
  transition: background-color 120ms ease-out, color 120ms ease-out;
}
button.cm-choice:hover { color: @cg_ink_strong; }
button.cm-choice:checked { background-color: @cg_lens_accent; color: @cg_on_accent; }
button.cm-choice:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: 2px; }
scale.cm-scale { padding: 10px 0; }
scale.cm-scale > trough { min-height: 6px; border-radius: 999px; border: none; background-color: alpha(@cg_ink, 0.14); }
scale.cm-scale > trough > highlight { border-radius: 999px; background-color: @cg_lens_accent; background-image: none; border: none; }
scale.cm-scale > trough > slider {
  min-width: 18px;
  min-height: 18px;
  margin: -6px;
  border: none;
  border-radius: 999px;
  background-image: none;
  background-color: @cg_ink_strong;
  box-shadow: 0 1px 4px alpha(black, 0.4);
}
.cm-error { color: @cg_error; }
.cm-command { padding: 10px 6px 10px 12px; border-radius: 14px; background-color: alpha(@cg_ink, 0.06); }
.cm-code { font-size: 12px; color: @cg_ink_body; }
button.cm-menu-item {
  min-height: 40px;
  padding: 0 12px;
  border: none;
  border-radius: 14px;
  background: none;
  box-shadow: none;
  color: @cg_ink;
  font-weight: 500;
  transition: background-color 120ms ease-out;
}
button.cm-menu-item:hover { background-color: alpha(@cg_ink, 0.08); }
button.cm-menu-item:disabled { color: alpha(@cg_ink, 0.38); }
button.cm-menu-item:focus-visible { outline: 2px solid @cg_lens_accent; outline-offset: -2px; }
separator.cm-sep { margin: 5px 10px; min-height: 1px; background-color: alpha(@cg_ink, 0.09); }
"#;
