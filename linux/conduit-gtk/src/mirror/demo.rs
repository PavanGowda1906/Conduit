//! Screenshots of the real page (cargo feature `demo`, `linux/scripts/design-shots.sh` with
//! `CONDUIT_MIRROR_CLIPS`): the app, its window and the controller are the real ones; the phone is the
//! engine's fake one playing clips, the basic view plays a clip too, the camera is painted. Every state is
//! labelled as a sample.

use super::controller::{Controller, Env, ExternalCamera, Tunnel, TunnelPhase};
use super::env::{measured, AppEnv};
use super::input_map::{Scroll, Touch};
use super::model::*;
use super::popovers::Kind;
use crate::design::snapshot;
use crate::embed::{DemoClip, Session, SessionOptions};
use crate::scrcpy_ui::prefs::MirrorSwitch;
use crate::scrcpy_ui::StreamRoute;
use crate::ui::{Ctx, Section};
use adw::prelude::*;
use conduit_mirror::{AudioChoice, VideoCodec};
use conduit_scrcpy::config::RecordFormat;
use gtk::{gdk, glib, graphene, gsk, pango};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

fn rgb(hex: u32) -> gdk::RGBA {
    let c = |s: u32| ((hex >> s) & 0xff) as f32 / 255.0;
    gdk::RGBA::new(c(16), c(8), c(0), 1.0)
}

fn a(hex: u32, alpha: f32) -> gdk::RGBA {
    let mut c = rgb(hex);
    c.set_alpha(alpha);
    c
}

struct Painter {
    snap: gtk::Snapshot,
    pen: gtk::Label,
}

impl Painter {
    fn rect(&self, x: f32, y: f32, w: f32, h: f32, r: f32, c: &gdk::RGBA) {
        let b = graphene::Rect::new(x, y, w, h);
        self.snap.push_rounded_clip(&gsk::RoundedRect::from_rect(b, r));
        self.snap.append_color(c, &b);
        self.snap.pop();
    }

    /// Text centred on `cx`, its top at `y`.
    fn text(&self, s: &str, cx: f32, y: f32, px: f64, weight: pango::Weight, c: &gdk::RGBA) {
        let l = self.pen.create_pango_layout(Some(s));
        let attrs = pango::AttrList::new();
        attrs.insert(pango::AttrFontDesc::new(&pango::FontDescription::from_string("Inter Variable")));
        attrs.insert(pango::AttrSize::new_size_absolute((px * f64::from(pango::SCALE)) as i32));
        attrs.insert(pango::AttrInt::new_weight(weight));
        l.set_attributes(Some(&attrs));
        let (w, _) = l.pixel_size();
        self.snap.save();
        self.snap.translate(&graphene::Point::new(cx - w as f32 / 2.0, y));
        self.snap.append_layout(&l, c);
        self.snap.restore();
    }

    fn sky(&self, w: f32, h: f32, stops: &[(f32, u32)]) {
        let stops: Vec<gsk::ColorStop> = stops.iter().map(|(o, c)| gsk::ColorStop::new(*o, rgb(*c))).collect();
        self.snap.append_linear_gradient(
            &graphene::Rect::new(0.0, 0.0, w, h),
            &graphene::Point::new(0.0, 0.0),
            &graphene::Point::new(0.0, h),
            &stops,
        );
    }

    fn ridge(&self, w: f32, h: f32, base: f32, amp: f32, phase: f32, c: &gdk::RGBA) {
        let cr = self.snap.append_cairo(&graphene::Rect::new(0.0, 0.0, w + 8.0, h + 8.0));
        cr.set_source_color(c);
        let (w, h) = (w + 8.0, h + 8.0);
        cr.move_to(0.0, f64::from(h));
        let n = 60;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let y = base - amp * ((t * 5.1 + phase).sin() * 0.6 + (t * 12.7 + phase * 2.0).sin() * 0.28 + (t * 27.0 + phase).sin() * 0.1);
            cr.line_to(f64::from(t * w), f64::from(y));
        }
        cr.line_to(f64::from(w), f64::from(h));
        cr.close_path();
        if let Err(e) = cr.fill() {
            log::debug!("sample picture: {e}");
        }
    }
}

/// A painted 16:9 camera picture that says it is a sample.
pub fn sample_camera() -> gdk::Paintable {
    painted_view(1920.0, 1080.0, "Sample camera picture")
}

fn painted_view(w: f32, h: f32, label: &str) -> gdk::Paintable {
    let p = Painter { snap: gtk::Snapshot::new(), pen: gtk::Label::new(None) };
    p.sky(w, h, &[(0.0, 0x7fa6d8), (0.55, 0xd9e2ee), (0.7, 0xf0dcc4), (1.0, 0x8c8f96)]);
    p.rect(w * 0.70, h * 0.16, h * 0.13, h * 0.13, h * 0.065, &rgb(0xfff4df));
    p.ridge(w, h, h * 0.60, h * 0.10, 0.9, &rgb(0x9fb0c8));
    p.ridge(w, h, h * 0.70, h * 0.09, 2.6, &rgb(0x6f86a4));
    p.ridge(w, h, h * 0.82, h * 0.07, 4.4, &rgb(0x3f5468));
    p.ridge(w, h, h * 0.94, h * 0.05, 5.6, &rgb(0x22313c));
    p.text(label, w / 2.0, h * 0.10, f64::from(h) * 0.040, pango::Weight::Semibold, &a(0x14202c, 0.80));
    finish(p, w, h)
}

fn finish(p: Painter, w: f32, h: f32) -> gdk::Paintable {
    let picture = p.snap.to_paintable(Some(&graphene::Size::new(w, h)));
    picture.unwrap_or_else(|| gdk::Paintable::new_empty(w as i32, h as i32))
}


// ---- The app around the controller -----------------------------------------------------------------

fn clip(name: &str, width: u32, height: u32) -> Option<DemoClip> {
    let path = PathBuf::from(std::env::var_os("CONDUIT_MIRROR_CLIPS")?).join(name);
    Some(DemoClip { path, codec: VideoCodec::H264, width, height })
}

fn options() -> SessionOptions {
    SessionOptions { audio: AudioChoice::Off, video_codec: VideoCodec::H264, ..SessionOptions::default() }
}

struct DemoEnv {
    app: Rc<AppEnv>,
    route: Cell<Option<StreamRoute>>,
}

impl Env for DemoEnv {
    fn phone(&self) -> Option<(String, String)> {
        Some(("sample".into(), "Sample phone".into()))
    }
    fn tunnel_up(&self) -> bool {
        true
    }
    fn direct(&self) -> Option<StreamRoute> {
        self.route.get()
    }
    fn blocker(&self) -> Option<String> {
        self.route.get().is_none().then(|| "Plug the phone in over USB to stream.".to_owned())
    }
    fn built_in(&self) -> bool {
        true
    }
    fn options(&self) -> SessionOptions {
        options()
    }
    fn prefers_external(&self) -> bool {
        false
    }
    fn external_running(&self) -> bool {
        false
    }
    fn start_external(&self) {}
    fn stop_external(&self) {}
    fn external_error(&self, _: bool) -> Option<String> {
        None
    }
    fn camera_in_app(&self) -> bool {
        true
    }
    fn external_camera(&self) -> ExternalCamera {
        ExternalCamera::Off
    }
    fn start_external_camera(&self) {}
    fn stop_external_camera(&self) {}
    fn camera_recording(&self) -> Option<Recording> {
        Some(Recording { seconds: 83.0, bytes: 13_002_342 })
    }
    fn toggle_camera_recording(&self) {}
    fn switch(&self, s: MirrorSwitch) -> bool {
        s != MirrorSwitch::StartOnOpen
    }
    fn set_switch(&self, _: MirrorSwitch, _: bool) {}
    fn stay_awake(&self) -> bool {
        true
    }
    fn set_stay_awake(&self, _: bool) {}
    fn edit_quality(&self, e: QualityEdit) {
        self.app.edit_quality(e);
    }
    fn recording_place(&self) -> (PathBuf, RecordFormat) {
        (std::env::temp_dir(), RecordFormat::Mkv)
    }
    fn keep_picture(&self, _: gdk::Texture, _: bool) {}
    fn decorate(&self, m: &mut StageModel) {
        self.app.decorate(m);
        m.sample = true;
        m.connection = Connection {
            state: "Ready to arm".into(),
            detail: "Plugged in: use Arm via USB.".into(),
            on: true,
            can_toggle: true,
            arm: Some("Arm via USB".into()),
            can_arm: true,
            idle_labels: ["Never", "30 min", "2 h"].map(str::to_owned).to_vec(),
            idle: 1,
            ..Default::default()
        };
    }
    fn notice(&self, _: &str) {}
}

/// The basic view: phases as the shots need them, pictures from a clip or painted.
struct DemoTunnel {
    session: Rc<Session>,
    camera: gdk::Paintable,
    phase: Cell<TunnelPhase>,
    mode: Cell<Option<StageMode>>,
    ended: Cell<Option<&'static str>>,
}

impl Tunnel for DemoTunnel {
    fn phase(&self) -> TunnelPhase {
        self.phase.get()
    }
    fn mode(&self) -> Option<StageMode> {
        self.mode.get()
    }
    fn note(&self) -> Option<String> {
        (self.phase.get() == TunnelPhase::Starting).then(|| "Allow screen sharing on your phone to start mirroring".into())
    }
    fn ended(&self) -> Option<String> {
        self.ended.get().map(str::to_owned)
    }
    fn picture(&self) -> Option<gdk::Paintable> {
        match (self.phase.get(), self.mode.get()) {
            (TunnelPhase::Off | TunnelPhase::Starting, _) => None,
            (_, Some(StageMode::Camera)) => Some(self.camera.clone()),
            _ => self.session.paintable(),
        }
    }
    fn snapshot(&self) -> Option<gdk::Texture> {
        None
    }
    fn stats(&self) -> Stats {
        match self.mode.get() {
            // Nothing is measured on a painted picture.
            Some(StageMode::Camera) => Stats { size: Some((1920, 1080)), ..Stats::default() },
            _ => measured(&self.session.stats().video, true),
        }
    }
    fn start(&self, mode: StageMode) {
        self.mode.set(Some(mode));
        self.ended.set(None);
        self.phase.set(if mode == StageMode::Camera { TunnelPhase::Live } else { TunnelPhase::Starting });
    }
    fn apply_quality(&self) {}
    fn stop(&self) {
        self.phase.set(TunnelPhase::Off);
    }
    fn set_paused(&self, _: bool) {}
    fn blocked(&self, c: Control) -> Option<String> {
        let full = matches!(c, Control::VolumeUp | Control::VolumeDown | Control::Keyboard | Control::ScreenOff | Control::Sound);
        (full && self.mode.get() != Some(StageMode::Camera)).then(|| "Needs the full view".into())
    }
    fn press(&self, _: Control) {}
    fn touch(&self, _: Touch) {}
    fn scroll(&self, _: Scroll) {}
    fn key(&self, _: KeyInput) {}
    fn torch(&self) -> bool {
        false
    }
    fn camera(&self) -> Camera {
        Camera { zoom: 2.4, zoom_range: (0.6, 10.0), ..Camera::default() }
    }
    fn zoom(&self, _: f64) {}
    fn lens(&self, _: usize) {}
    fn recording(&self) -> Option<Recording> {
        None
    }
    fn toggle_recording(&self) {}
}

struct Demo {
    dir: PathBuf,
    env: Rc<DemoEnv>,
    tunnel: Rc<DemoTunnel>,
}

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static DEMO: RefCell<Option<Rc<Demo>>> = const { RefCell::new(None) };
}

/// What the controller works with while the shots are taken.
pub(super) fn parts(app: &Rc<AppEnv>, ctx: &Ctx) -> Option<(Rc<dyn Env>, Rc<dyn Tunnel>, Rc<Session>)> {
    let dir = DIR.with(|d| d.borrow().clone())?;
    let clips = [clip("1080x2400.h264", 1080, 2400)?, clip("2400x1080.h264", 2400, 1080)?];
    let session = Session::demo(ctx.hub.runtime(), &clips, options())?;
    let env = Rc::new(DemoEnv { app: Rc::clone(app), route: Cell::new(Some(StreamRoute::Usb)) });
    let tunnel = Rc::new(DemoTunnel {
        session: Session::demo(ctx.hub.runtime(), &clips[..1], options())?,
        camera: sample_camera(),
        phase: Cell::default(),
        mode: Cell::new(None),
        ended: Cell::new(None),
    });
    DEMO.with(|d| *d.borrow_mut() = Some(Rc::new(Demo { dir, env: env.clone(), tunnel: tunnel.clone() })));
    Some((env, tunnel, session))
}

// ---- The shots ----------------------------------------------------------------------------------------

/// Takes the shots and quits, when `CONDUIT_MIRROR_CLIPS` and the snapshot directory are set. Call it
/// before `design::install`, which would photograph every section instead.
pub fn run(ctx: &Ctx) {
    let Some(dir) = snapshot::dir().filter(|_| std::env::var_os("CONDUIT_MIRROR_CLIPS").is_some()) else { return };
    std::env::remove_var(snapshot::ENV_DIR);
    DIR.with(|d| *d.borrow_mut() = Some(dir));
    snapshot::freeze_motion();
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        wait(2500).await;
        crate::ui::window::show_mirror_page(&ctx, "mirror");
        wait(1500).await;
        match (DEMO.with(|d| d.borrow().clone()), super::existing()) {
            (Some(demo), Some(mirror)) => shoot(&ctx, &demo, &mirror.controller).await,
            _ => log::warn!("snapshot: the sample phone did not start"),
        }
        ctx.app.quit();
    });
}

async fn wait(ms: u64) {
    glib::timeout_future(Duration::from_millis(ms)).await;
}

/// Waits until `w` has drawn `n` more frames (eight seconds at most).
async fn frames(w: &impl IsA<gtk::Widget>, n: u32) {
    let seen = Rc::new(Cell::new(0));
    let s = Rc::clone(&seen);
    w.as_ref().add_tick_callback(move |_, _| {
        s.set(s.get() + 1);
        if s.get() > n { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
    });
    for _ in 0..80 {
        if seen.get() > n {
            return;
        }
        wait(100).await;
    }
    log::warn!("snapshot: only {} frames were drawn", seen.get());
}

async fn save(w: &impl IsA<gtk::Widget>, dir: &Path, name: &str) {
    let path = dir.join(format!("{name}.png"));
    let mut last = String::new();
    for _ in 0..20 {
        // The display nobody looks at draws about once a second: finish a waiting layout now.
        if let Some(c) = w.as_ref().first_child().filter(|_| w.is::<gtk::Window>()) {
            c.allocate(c.width(), c.height(), -1, None);
            // Every picture of the video discards the drawing that `save` wants to use.
            w.as_ref().snapshot_child(&c, &gtk::Snapshot::new());
        }
        match snapshot::save(w, &path, None) {
            Ok(()) => return,
            Err(e) => last = e,
        }
        wait(100).await;
    }
    log::warn!("snapshot: {name}: {last}");
}

async fn until_live(c: &Rc<Controller>) {
    for _ in 0..60 {
        if c.phase() == Phase::Live {
            // The numbers need a second.
            return wait(1800).await;
        }
        wait(100).await;
    }
    log::warn!("snapshot: the sample did not go live");
}

/// A full screen's worth, a common window, a small one, half a tiled monitor, and wide again: the
/// window must follow both ways.
const SIZES: [(i32, i32); 5] = [(1536, 864), (1280, 820), (760, 700), (716, 822), (1536, 864)];

async fn shoot(ctx: &Ctx, demo: &Demo, c: &Rc<Controller>) {
    let Some(win) = ctx.window() else { return };
    if let Err(e) = std::fs::create_dir_all(&demo.dir) {
        return log::warn!("snapshot: cannot create the output directory: {e}");
    }
    let (env, tunnel) = (&demo.env, &demo.tunnel);
    let rest = || {
        c.stop();
        env.route.set(Some(StreamRoute::Usb));
        tunnel.ended.set(None);
        c.set_mode(StageMode::Screen);
        c.follow();
    };
    let theme = crate::theme::install(ctx);
    for (scheme, cs) in snapshot::schemes(std::env::var(snapshot::ENV_SCHEMES).ok().as_deref()) {
        use crate::theme::store::Appearance;
        theme.set_appearance(if cs == adw::ColorScheme::ForceDark { Appearance::Dark } else { Appearance::Light });
        // `CONDUIT_MIRROR_ONLY=windows`: only full screen and the phone's own window.
        let only = std::env::var_os("CONDUIT_MIRROR_ONLY").is_some();
        for (n, (w, h)) in SIZES.into_iter().enumerate().filter(|(n, _)| !only || *n == SIZES.len() - 1) {
            let again = n == SIZES.len() - 1;
            win.set_visible(false);
            win.set_size_request(w, h);
            win.set_default_size(w, h);
            win.present();
            wait(900).await;
            let shot = async |name: &str| {
                wait(200).await;
                // Every nested breakpoint takes a frame to settle, and this display draws few.
                frames(&win, 4).await;
                save(&win, &demo.dir, &format!("mirror-{name}-{w}x{h}-{scheme}")).await;
                // A page that asks for more than the window has hangs over its edge.
                if win.width() != w {
                    log::warn!("snapshot: {name}: the window is {} px wide, not {w}", win.width());
                }
            };
            rest();
            ctx.navigate(Section::Mirror);
            if again {
                c.start(StageMode::Screen);
                until_live(c).await;
                shot("wide-again").await;
                continue;
            }
            shot("idle").await;
            // The phone stays while the user goes on in the app.
            ctx.navigate(Section::Home);

            c.start(StageMode::Screen);
            until_live(c).await;
            shot("live").await;
            if crate::design::mac::enabled() {
                ctx.navigate(Section::Mirror);
                shot("page").await;
            }
            c.toggle_stats();
            c.press(Control::Rotate);
            wait(2500).await;
            shot("landscape").await;
            c.toggle_stats();
            rest();

            env.route.set(None);
            c.start(StageMode::Screen);
            shot("starting").await;
            tunnel.phase.set(TunnelPhase::Live);
            c.follow();
            shot("tunnel").await;
            tunnel.phase.set(TunnelPhase::Lost);
            c.follow();
            shot("reconnecting").await;
            tunnel.ended.set(Some("Stopped on the phone"));
            tunnel.phase.set(TunnelPhase::Off);
            c.follow();
            shot("ended").await;
            rest();

            if crate::design::mac::enabled() {
                ctx.navigate(Section::Camera);
                shot("camera-idle").await;
            }
            c.start(StageMode::Camera);
            shot("camera").await;
            rest();
        }
        let Some(stage) = super::page::existing().map(|p| Rc::clone(p.stage())) else { continue };
        for (name, kind, mode) in [
            ("quality", Kind::Quality, StageMode::Screen),
            ("connection", Kind::Connection, StageMode::Screen),
            ("options", Kind::Options, StageMode::Screen),
            ("more", Kind::More, StageMode::Screen),
            ("webcam", Kind::Webcam, StageMode::Camera),
            ("camera-options", Kind::Options, StageMode::Camera),
        ] {
            c.set_mode(mode);
            wait(300).await;
            stage.open(kind);
            wait(1200).await;
            if let Some(p) = stage.open_popover() {
                save(&p, &demo.dir, &format!("popover-{name}-{scheme}")).await;
                p.popdown();
            }
            wait(300).await;
        }
        c.set_mode(StageMode::Screen);
        until_live(c).await;
        c.press(Control::FullScreen);
        wait(1200).await;
        save(&win, &demo.dir, &format!("mirror-full-{scheme}")).await;
        c.press(Control::FullScreen);
        wait(500).await;
        c.press(Control::PopOut);
        wait(1500).await;
        save(&win, &demo.dir, &format!("mirror-popped-page-{scheme}")).await;
        if let Some(w) = stage.root().root() {
            save(&w, &demo.dir, &format!("mirror-popped-window-{scheme}")).await;
        }
        c.press(Control::PopOut);
        wait(800).await;
        frames(&win, 5).await;
        save(&win, &demo.dir, &format!("mirror-back-{scheme}")).await;
        // There and back once more: the first trip must not leave anything behind.
        c.press(Control::PopOut);
        wait(1500).await;
        c.press(Control::PopOut);
        frames(&win, 5).await;
        save(&win, &demo.dir, &format!("mirror-back-again-{scheme}")).await;
        rest();
    }
}
