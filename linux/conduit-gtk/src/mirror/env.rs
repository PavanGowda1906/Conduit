//! The app behind the Mirror page: [`AppEnv`] (routes, settings, scrcpy windows, files) and
//! [`AppTunnel`] (the basic view of `wireless_video`).

use super::controller::{Env, ExternalCamera, Tunnel, TunnelPhase};
use super::dark_panels::DarkPanels;
use super::input_map::{Frac, Scroll, Touch, TouchPhase};
use super::last_take::LastTake;
use super::model::*;
use super::physical::Physical;
use super::shaped_camera::{keeps_its_shape, shape_with_sound, stays_silent, Around, Reach as ShapeReach, ShapedCamera, Wish};
use crate::client::HubEvent;
use crate::embed::{Session, SessionOptions};
use crate::features::flashlight::{CameraLight, TorchRoute, TorchTile};
use crate::scrcpy_ui::prefs::{self, MirrorSwitch};
use crate::scrcpy_ui::{mirror_prefs, Scrcpy, StreamRoute};
use crate::ui::Ctx;
use crate::video;
use crate::wireless_video::adb_input::keycode as key;
use crate::wireless_video::controller::{self as wv, Control as Reach, WirelessVideo};
use crate::wireless_video::geometry::{classify_press, scroll_swipe, Gesture, GestureKind};
use crate::wireless_video::{self, MAX_FPS, MAX_MBPS};
use conduit_ffi::{WirelessLens, WirelessStreamKind};
use conduit_scrcpy::camera::{self as cam, VideoDevice};
use conduit_adb::Serial;
use conduit_scrcpy::config::{CameraAspectRatio, CameraFacing, MirrorOptions, RecordFormat, RotationLock};
use conduit_scrcpy::panel::Outcome;
use conduit_scrcpy::pcmode_session::LocalFuture;
use conduit_scrcpy::screen_power;
use conduit_scrcpy::SessionKey;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

/// The rows measured numbers become. Rates need a full second first.
pub fn measured(v: &video::Stats, settled: bool) -> Stats {
    let size = v.format.map(|f| f.upright());
    Stats {
        size,
        fps: settled.then_some(f64::from(v.presented_fps)),
        mbps: settled.then_some(f64::from(v.kbps) / 1000.0).filter(|m| *m > 0.0),
        delay_ms: (settled && v.decode_ms > 0.0).then_some(f64::from(v.decode_ms)),
    }
}

// ---- The app ---------------------------------------------------------------------------------------

/// What the page's camera card shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct CameraSettings {
    pub front: bool,
    pub view: prefs::CameraView,
    /// The lens's largest zoom, once the phone told it.
    pub most_zoom: Option<f64>,
    pub aspect: Option<CameraAspectRatio>,
    /// Why the camera in this window keeps its own shape for now.
    pub shape_note: Option<String>,
    /// How the phone is held, while the orientation is Auto.
    pub physical: Option<u16>,
    pub light: TorchTile,
    pub recording: Option<Recording>,
}

pub struct AppEnv {
    ctx: Ctx,
    scrcpy: Rc<Scrcpy>,
    webcams: RefCell<Option<Vec<VideoDevice>>>,
    physical: Rc<Physical>,
}

impl AppEnv {
    pub fn new(ctx: &Ctx, scrcpy: &Rc<Scrcpy>) -> Rc<AppEnv> {
        let physical = Physical::new(ctx);
        Rc::new(AppEnv { ctx: ctx.clone(), scrcpy: Rc::clone(scrcpy), webcams: RefCell::new(None), physical })
    }

    pub(super) fn physical(&self) -> &Rc<Physical> {
        &self.physical
    }

    /// The phone tells how it is held while the camera runs and its orientation is Auto.
    pub(super) fn follow_phone(&self) {
        self.physical.follow(crate::ui::home::camera_on() && self.scrcpy.camera.view().orientation.is_none());
    }

    pub(super) fn ctx(&self) -> &Ctx {
        &self.ctx
    }

    fn extra(&self, f: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) {
        self.ctx.update_settings(|s| f(&mut s.extra));
    }

    /// Looks for webcam devices (v4l2loopback) and tells the listeners.
    pub fn scan_webcams(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        self.ctx.hub.spawn_blocking(cam::loopback_devices, move |list| {
            if let Some(e) = me.upgrade() {
                *e.webcams.borrow_mut() = Some(list);
                e.scrcpy.changed.emit();
            }
        });
    }

    /// Feeds the camera to the nth device, or to none.
    pub fn feed_webcam(&self, i: Option<usize>) {
        let path = i.and_then(|i| self.webcams.borrow().as_ref().and_then(|l| l.get(i).map(|d| d.path.clone())));
        self.scrcpy.camera.set_sink(path);
    }

    pub fn connection(&self, e: ConnectionEdit) {
        let w = &self.scrcpy.wireless;
        match e {
            ConnectionEdit::Enabled(on) => w.set_enabled(on),
            ConnectionEdit::Arm => w.arm(),
            ConnectionEdit::Disarm => w.disarm(false),
            ConnectionEdit::Idle(i) => {
                if let Some(v) = prefs::IDLE_CHOICES.get(i) {
                    w.set_idle_auto_disarm(*v);
                }
            }
        }
    }

    /// The phone's screen shape, for the empty stage and window sizes.
    pub fn learn_aspect(&self, w: u32, h: u32) {
        let mut extra = self.ctx.settings.borrow().extra.clone();
        if prefs::write_phone_aspect(&mut extra, f64::from(w), f64::from(h)) {
            self.extra(|e| {
                prefs::write_phone_aspect(e, f64::from(w), f64::from(h));
            });
        }
    }

    pub fn option(&self, id: OptId, mode: StageMode) {
        let c = &self.scrcpy.camera;
        let flip = |s: MirrorSwitch| self.set_switch(s, !self.switch(s));
        match id {
            OptId::StartOnOpen => flip(MirrorSwitch::StartOnOpen),
            OptId::TrueMouse => {
                let on = crate::embed::host::true_mouse(&self.ctx.settings.borrow().extra, false);
                crate::embed::host::set_true_mouse(&self.ctx, false, !on);
            }
            OptId::ScreenOffAtStart => self.ctx.update_settings(|s| s.turn_screen_off = !s.turn_screen_off),
            OptId::PreferExternal if mode == StageMode::Camera => {
                self.extra(|e| {
                    let on = prefs::camera_prefers_scrcpy(e);
                    prefs::write_camera_prefers_scrcpy(e, !on);
                });
            }
            OptId::PreferExternal => self.extra(|e| {
                let on = wireless_video::prefers_scrcpy(e);
                wireless_video::write_prefers_scrcpy(e, !on);
            }),
            OptId::Microphone => {
                let mut r = c.recording_settings();
                r.include_microphone = !r.include_microphone;
                c.set_recording_settings(r);
                // Asked for again: also where it did not start before.
                super::camera_shape_changed();
            }
            OptId::CameraWindow => {
                let on = prefs::camera_show_window(&self.ctx.settings.borrow().extra);
                c.set_show_window(!on);
            }
            OptId::RecordMkv => {
                let mut r = c.recording_settings();
                r.format = if r.format == RecordFormat::Mkv { RecordFormat::Mp4 } else { RecordFormat::Mkv };
                c.set_recording_settings(r);
            }
            OptId::RecordFolder => self.choose_folder(),
            OptId::OpenFolder => self.open_folder(),
        }
    }

    fn choose_folder(&self) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Choose a folder for recordings");
        dialog.set_accept_label(Some("Use folder"));
        dialog.set_initial_folder(Some(&gio::File::for_path(self.scrcpy.camera.recording_dir())));
        let (ctx, s) = (self.ctx.clone(), Rc::clone(&self.scrcpy));
        dialog.select_folder(self.ctx.window().as_ref(), None::<&gio::Cancellable>, move |r| {
            let Ok(file) = r else { return };
            let path = file.path().map(|p| p.display().to_string());
            let Some(path) = path.filter(|p| cam::is_usable_directory_path(p)) else {
                return ctx.toast("That folder can't be used for recordings; pick another one.");
            };
            let mut rs = s.camera.recording_settings();
            rs.directory_path = Some(path);
            s.camera.set_recording_settings(rs);
        });
    }

    fn open_folder(&self) {
        let dir = self.scrcpy.camera.recording_dir();
        if !dir.is_dir() {
            return self.ctx.toast("The folder is created with the first recording");
        }
        let ctx = self.ctx.clone();
        gtk::FileLauncher::new(Some(&gio::File::for_path(dir))).launch(
            self.ctx.window().as_ref(),
            None::<&gio::Cancellable>,
            move |r| {
                if r.is_err() {
                    ctx.toast("The folder could not be opened.");
                }
            },
        );
    }

    /// The camera's saved settings, the same for both ways to show it.
    pub(super) fn camera(&self) -> CameraSettings {
        let c = &self.scrcpy.camera;
        let live = wireless_video::existing().filter(|v| v.is_active(WirelessStreamKind::Camera));
        let limits = live.map(|v| v.camera_limits());
        let recording = c.take_progress().map(|(seconds, bytes)| Recording { seconds, bytes });
        let shaped = super::shaped_camera_on();
        let light = CameraLight {
            front: c.facing() == CameraFacing::Front,
            on: c.view().torch,
            has_flash: shaped || limits.is_some_and(|l| l.0),
            recording: recording.is_some(),
        };
        CameraSettings {
            front: light.front,
            view: c.view(),
            most_zoom: limits.map(|l| l.1).filter(|z| *z > 1.0),
            aspect: c.aspect(),
            shape_note: (c.aspect().is_some() && !shaped && self.scrcpy.camera_in_app())
                .then(|| super::why_no_shape().or_else(|| limits.map(|_| SHAPE_LATER.to_owned())))
                .flatten(),
            physical: c.view().orientation.is_none().then(|| self.physical.degrees()),
            light: crate::features::start(&self.ctx).flashlight.tile(c.is_running() || c.is_busy(), light),
            recording,
        }
    }

    pub(super) fn last_take(&self) -> Option<LastTake> {
        let sample = || crate::design::demo::enabled().then(LastTake::sample);
        self.scrcpy.camera.last_take().or_else(sample)
    }

    pub(super) fn rotation_lock(&self) -> RotationLock {
        mirror_prefs::rotation_lock(&self.ctx.settings.borrow().extra)
    }

    pub(super) fn set_rotation_lock(&self, r: RotationLock) {
        self.extra(|e| mirror_prefs::write_rotation_lock(e, r));
    }

    pub(super) fn set_aspect(&self, aspect: Option<CameraAspectRatio>) {
        self.scrcpy.camera.set_aspect(aspect);
    }

    /// The running camera's light, else the phone's flashlight.
    pub(super) fn toggle_torch(&self) {
        let light = self.camera().light;
        match light.route {
            _ if !light.can => {}
            TorchRoute::Flashlight => crate::features::start(&self.ctx).flashlight.toggle(),
            _ => self.edit_camera(|v| v.torch = !v.torch),
        }
    }

    pub(super) fn set_front_camera(&self, on: bool) {
        self.scrcpy.camera.set_facing(if on { CameraFacing::Front } else { CameraFacing::Back });
    }

    pub(super) fn edit_camera(&self, f: impl FnOnce(&mut prefs::CameraView)) {
        let mut v = self.scrcpy.camera.view();
        f(&mut v);
        self.scrcpy.camera.set_view(v);
    }

    pub(super) fn webcam(&self) -> Webcam {
        let sink = prefs::webcam_sink(&self.ctx.settings.borrow());
        let list = self.webcams.borrow();
        Webcam {
            selected: sink.as_ref().and_then(|s| list.as_ref()?.iter().position(|d| d.path == *s)),
            devices: list.as_ref().map(|l| l.iter().map(|d| (d.name.clone(), d.path.display().to_string())).collect()),
            feeding: sink.is_some()
                && (self.scrcpy.camera.is_running() || wireless_video::existing().is_some_and(|v| v.feeds_webcam())),
        }
    }

    /// Why a camera recording has no sound although the microphone is switched on.
    pub(super) fn why_silent(&self) -> Option<String> {
        let s = &self.scrcpy;
        if s.camera.is_running() || !s.camera_in_app() {
            return s.scrcpy_blocker();
        }
        let away = !self.ctx.state.with(|d| d.is_active()) && s.blocker().is_some();
        (!away).then(super::why_silent).flatten()
    }

    pub(super) fn options_of(&self, mode: StageMode) -> Vec<Opt> {
        let st = self.ctx.settings.borrow();
        let switch = |id, title, detail: &str, on| Opt { id, title, detail: detail.to_owned(), on: Some(on) };
        let rec = prefs::recording_settings(&st.extra);
        let dir = prefs::display_path(&prefs::recording_dir(&rec));
        let mic = self.why_silent().unwrap_or_else(|| "With the video; it is not played here".into());
        let mut out = match mode {
            StageMode::Screen => vec![
                switch(OptId::StartOnOpen, "Start when I open Mirror", "", MirrorSwitch::StartOnOpen.read(&st.extra)),
                switch(OptId::ScreenOffAtStart, "Start with the phone's screen off", "Needs the cable or Screen over Wi-Fi", st.turn_screen_off),
                switch(OptId::PreferExternal, "Always use a separate window", "", wireless_video::prefers_scrcpy(&st.extra)),
            ],
            StageMode::Camera => vec![
                switch(OptId::Microphone, "Record the phone's microphone", &mic, rec.include_microphone),
                switch(OptId::CameraWindow, "Show the webcam's picture", "In a separate window", prefs::camera_show_window(&st.extra)),
                switch(OptId::PreferExternal, "Always use a separate window", "", prefs::camera_prefers_scrcpy(&st.extra)),
            ],
        };
        if mode == StageMode::Screen && conduit_mirror::true_mouse::is_built_in() {
            let on = crate::embed::host::true_mouse(&st.extra, false);
            out.push(switch(OptId::TrueMouse, "Mouse drag selects text", "Instead of scrolling. From the next start, and not with a rotation lock", on));
        }
        out.push(switch(OptId::RecordMkv, "Record as MKV", "Playable even if Conduit is interrupted", rec.format == RecordFormat::Mkv));
        out.push(Opt { id: OptId::RecordFolder, title: "Recording folder", detail: dir, on: None });
        out.push(Opt { id: OptId::OpenFolder, title: "Open the recording folder", detail: String::new(), on: None });
        out
    }

    fn quality(&self, m: &StageModel) -> Quality {
        let st = self.ctx.settings.borrow();
        let preset = prefs::preset_from_key(&st.mirror_preset);
        let o = prefs::mirror_options(&st);
        let (mbps, fps) = (st.mirror_bit_rate_mbps, prefs::nearest_fps(st.mirror_fps));
        let p = MirrorOptions::preset(preset);
        let same = p.codec == o.codec && p.max_size == o.max_size && o.max_fps.is_some();
        let own = prefs::preset_values(preset) == (mbps, fps) && same;
        let mut q = Quality {
            preset: own.then_some(preset),
            fps,
            auto_fps: o.max_fps.is_none(),
            max_size: o.max_size,
            mbps,
            codec: o.codec,
            camera: prefs::camera_view(&st.extra).quality,
            saved: prefs::preset_from_key(&st.mirror_preset),
            own_codec: prefs::mirror_codec(&st.extra).is_some(),
            ..Quality::default()
        };
        drop(st);
        let basic = m.is_basic();
        q.codec_choice = !basic;
        if basic {
            q.codec = conduit_scrcpy::config::VideoCodec::H264;
            if let Some(v) = wireless_video::existing() {
                let real = v.mirror_quality();
                if real.slow_link {
                    q.note = Some(format!("This connection carries about {} Mbit/s, so the picture uses that.", real.mbps));
                } else if real.fps_wanted.is_some() || real.mbps_wanted.is_some() {
                    q.note = Some(format!("The basic view goes up to {MAX_FPS} fps and {MAX_MBPS} Mbit/s."));
                }
            }
        } else if m.mode == StageMode::Camera && m.phase.is_running() {
            let limit = wireless_video::existing().and_then(|v| v.camera_limit());
            q.note = limit.map(|l| format!("Pictures came late over this connection, so the camera runs at {} for now.", l.title()));
        }
        q
    }
}

/// Where screenshots and photos go.
pub(super) fn picture_dir() -> Option<PathBuf> {
    glib::user_special_dir(glib::UserDirectory::Downloads).map(|d| d.join("Conduit"))
}

/// Writes `png` as `<what> <stamp>.png` into `dir`, never over another file.
fn save_png(dir: &Path, what: &str, stamp: &str, png: &[u8]) -> Option<String> {
    use std::io::Write;
    std::fs::create_dir_all(dir).ok()?;
    for n in 1..100 {
        let name = if n == 1 { format!("{what} {stamp}.png") } else { format!("{what} {stamp} {n}.png") };
        match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
            Ok(mut f) => return f.write_all(png).ok().map(|()| name),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

impl Env for AppEnv {
    fn phone(&self) -> Option<(String, String)> {
        self.ctx.state.with(|d| d.paired_summary().map(|p| (p.peer_id.clone(), d.phone_name())))
    }

    fn tunnel_up(&self) -> bool {
        self.ctx.state.with(|d| d.is_active())
    }

    fn air(&self) -> &'static str {
        self.ctx.state.with(|d| d.air_name())
    }

    fn paused_on_phone(&self) -> bool {
        self.ctx.state.with(|d| !d.is_active() && d.session.problem == Some(conduit_ffi::ConnectionProblem::PausedOnPhone))
    }

    fn direct(&self) -> Option<StreamRoute> {
        self.scrcpy.stream_target().map(|s| StreamRoute::of(&s))
    }

    fn blocker(&self) -> Option<String> {
        self.scrcpy.blocker()
    }

    fn built_in(&self) -> bool {
        wireless_video::BUILT_IN
    }

    fn options(&self) -> SessionOptions {
        SessionOptions::mirror(&prefs::mirror_options(&self.ctx.settings.borrow()))
    }

    fn prefers_external(&self) -> bool {
        wireless_video::prefers_scrcpy(&self.ctx.settings.borrow().extra) && self.ctx.scrcpy_program().is_some()
    }

    fn external_running(&self) -> bool {
        self.scrcpy.is_running(&SessionKey::Screen)
    }

    fn start_external(&self) {
        self.scrcpy.start_mirror();
    }

    fn stop_external(&self) {
        self.scrcpy.stop(SessionKey::Screen);
    }

    fn external_error(&self, camera: bool) -> Option<String> {
        if camera {
            self.scrcpy.camera.last_error()
        } else {
            self.scrcpy.exit_message(&SessionKey::Screen)
        }
    }

    fn camera_in_app(&self) -> bool {
        self.scrcpy.camera_in_app()
    }

    fn external_camera(&self) -> ExternalCamera {
        let c = &self.scrcpy.camera;
        if c.is_busy() {
            return ExternalCamera::Busy;
        }
        if !c.is_running() {
            return ExternalCamera::Off;
        }
        let st = self.ctx.settings.borrow();
        ExternalCamera::On(match (prefs::webcam_sink(&st).is_some(), prefs::camera_show_window(&st.extra)) {
            (true, true) => "The camera is your webcam, and shows in a separate window.".into(),
            (true, false) => "The camera is your webcam.".into(),
            _ => "The camera is open in a separate window.".into(),
        })
    }

    fn start_external_camera(&self) {
        self.scrcpy.camera.start();
    }

    fn stop_external_camera(&self) {
        self.scrcpy.camera.stop();
    }

    fn camera_recording(&self) -> Option<Recording> {
        self.scrcpy.camera.take_progress().map(|(seconds, bytes)| Recording { seconds, bytes })
    }

    fn toggle_camera_recording(&self) {
        self.scrcpy.camera.toggle_recording();
    }

    fn switch(&self, s: MirrorSwitch) -> bool {
        s.read(&self.ctx.settings.borrow().extra)
    }

    fn set_switch(&self, s: MirrorSwitch, on: bool) {
        self.extra(|e| s.write(e, on));
    }

    fn stay_awake(&self) -> bool {
        self.ctx.settings.borrow().stay_awake
    }

    fn set_stay_awake(&self, on: bool) {
        self.ctx.update_settings(|s| s.stay_awake = on);
    }

    fn starts_dark(&self) -> bool {
        self.ctx.settings.borrow().turn_screen_off
    }

    fn set_starts_dark(&self, on: bool) {
        self.ctx.update_settings(|s| s.turn_screen_off = on);
    }

    fn edit_quality(&self, e: QualityEdit) {
        if let QualityEdit::Camera(q) = e {
            let mut v = self.scrcpy.camera.view();
            v.quality = q;
            return self.scrcpy.camera.set_view(v);
        }
        self.ctx.update_settings(|s| match e {
            QualityEdit::Look(l) => {
                let (_, fps, mbps) = l.values();
                s.mirror_preset = l.key().to_owned();
                s.mirror_bit_rate_mbps = mbps;
                s.mirror_fps = fps;
                mirror_prefs::forget_own(&mut s.extra);
            }
            QualityEdit::Preset(p) => {
                let (mbps, fps) = prefs::preset_values(p);
                s.mirror_preset = prefs::preset_key(p).to_owned();
                s.mirror_bit_rate_mbps = mbps;
                s.mirror_fps = fps;
                mirror_prefs::forget_own(&mut s.extra);
            }
            QualityEdit::Fps(f) => {
                s.mirror_fps = f;
                mirror_prefs::write_auto_fps(&mut s.extra, false);
            }
            QualityEdit::AutoFps => mirror_prefs::write_auto_fps(&mut s.extra, true),
            QualityEdit::MaxSize(px) => mirror_prefs::write_max_size(&mut s.extra, px),
            QualityEdit::Mbps(m) => s.mirror_bit_rate_mbps = m,
            QualityEdit::Codec(c) => prefs::write_mirror_codec(&mut s.extra, Some(c)),
            QualityEdit::Camera(_) => {}
        });
    }

    fn recording_place(&self) -> (PathBuf, RecordFormat) {
        let c = &self.scrcpy.camera;
        (c.recording_dir(), c.recording_settings().format)
    }

    fn keep_picture(&self, t: gdk::Texture, camera: bool) {
        let dir = picture_dir();
        let stamp = glib::DateTime::now_local().and_then(|t| t.format("%Y-%m-%d %H%M%S")).map(String::from).unwrap_or_default();
        let ctx = self.ctx.clone();
        glib::spawn_future_local(async move {
            let done = gio::spawn_blocking(move || {
                let png = t.save_to_png_bytes();
                let what = if camera { "Camera" } else { "Screen" };
                let name = dir.and_then(|d| save_png(&d, what, &stamp, &png));
                (png.to_vec(), name)
            })
            .await;
            let Ok((png, name)) = done else { return ctx.toast("The picture could not be saved") };
            crate::features::start(&ctx).clipboard.copy_image_then("image/png", png, move |there| {
                ctx.toast(&match (there, name) {
                    (true, Some(n)) => format!("Copied, and saved to Downloads/Conduit as {n}"),
                    (true, None) => "Copied. It could not be saved to Downloads/Conduit.".to_owned(),
                    (false, Some(n)) => format!("Saved to Downloads/Conduit as {n}. It could not be copied."),
                    (false, None) => "The picture could be neither copied nor saved".to_owned(),
                });
            });
        });
    }

    fn decorate(&self, m: &mut StageModel) {
        m.quality = self.quality(m);
        let w = &self.scrcpy.wireless;
        let idle = prefs::IDLE_CHOICES.iter().position(|i| *i == w.idle_auto_disarm()).unwrap_or(0);
        m.connection = Connection::from_wireless(&w.status(), idle, w.last_error().or_else(|| w.notice()));
        m.options = self.options_of(m.mode);
        m.aspect = prefs::phone_aspect(&self.ctx.settings.borrow().extra);
        if m.mode == StageMode::Camera {
            m.webcam = self.webcam();
        }
    }

    fn notice(&self, text: &str) {
        self.ctx.toast(text);
    }

    fn remember_dark(&self, phone: &Serial, dark: bool) {
        let noted = dark_panels(&self.ctx);
        let mut now = noted.clone();
        now.set(number_of(&self.scrcpy, phone).as_deref(), dark);
        if now != noted {
            self.extra(|e| now.save(e));
        }
    }

    fn left_dark(&self) -> Option<Serial> {
        let phone = self.scrcpy.stream_target()?;
        dark_panels(&self.ctx).concerns(number_of(&self.scrcpy, &phone).as_deref()).then_some(phone)
    }

    fn light(&self, phone: Serial, wake: bool) -> LocalFuture<'static, bool> {
        let Some(adb) = self.ctx.adb() else { return Box::pin(async { false }) };
        let lit = self.ctx.hub.run(async move { screen_power::light(&adb, &phone, wake).await.is_ok() });
        Box::pin(async move { lit.await == Some(true) })
    }

    fn panel_changed(&self, off: bool) {
        if let Some(q) = self.scrcpy.quick() {
            q.note_screen_off(off);
        }
        // PC Mode shows it too.
        let s = Rc::clone(&self.scrcpy);
        glib::idle_add_local_once(move || s.changed.emit());
    }

    fn panel_outcome(&self, o: Outcome) {
        let (title, detail) = o.words();
        self.ctx.toast(&if detail.is_empty() { title.to_owned() } else { format!("{title}. {detail}") });
    }

    fn power_on_by_command(&self, panel_off: bool) -> bool {
        let off = !panel_off && self.scrcpy.quick().is_some_and(|q| q.is_screen_off());
        if off {
            crate::shortcuts::handlers::switch_screen_by_command(&self.ctx);
        }
        off
    }
}

/// The glass is dark on the mirror's account: a crash or a lost link still gets it lit later.
pub(super) fn dark_panels(ctx: &Ctx) -> DarkPanels {
    DarkPanels::load(&ctx.settings.borrow().extra)
}

/// The phone's own serial number, whichever way leads to it.
pub(super) fn number_of(scrcpy: &Scrcpy, phone: &Serial) -> Option<String> {
    if phone.is_bridge() { scrcpy.wireless.armed_serial_no() } else { Some(phone.as_str().to_owned()) }
}

// ---- The basic view --------------------------------------------------------------------------------

const SHAPE_LATER: &str = "The shape shows from the camera's next start.";
const LOCKED: &str = "Locked while recording";
/// The most a lens is asked for before the phone told its own limit.
pub(super) const ZOOM: f64 = 8.0;
/// The phone app's camera is closed by then, so another program can have it.
const CAMERA_FREE: Duration = Duration::from_millis(700);
const NEEDS_FULL: &str = "Needs the cable or Screen over Wi-Fi";
/// Typed characters go out together after this pause.
const TYPE_PAUSE: Duration = Duration::from_millis(60);
/// A scroll is one swipe, sent when the wheel rests.
const SCROLL_PAUSE: Duration = Duration::from_millis(120);

pub struct AppTunnel {
    me: Weak<AppTunnel>,
    ctx: Ctx,
    video: Rc<WirelessVideo>,
    /// The camera in a chosen shape, which the phone app's stream can't have.
    shaped: Rc<ShapedCamera>,
    physical: Rc<Physical>,
    /// The shape that did not start, over which client, and why.
    refused: RefCell<Option<(Option<CameraAspectRatio>, u64, String)>>,
    /// The shaped camera makes room for the phone app's.
    handing: Cell<bool>,
    /// The shape of a camera that runs over adb because a recording is to have the phone's microphone.
    for_sound: Cell<Option<CameraAspectRatio>>,
    /// The last camera was the shaped one.
    was_shaped: Cell<bool>,
    /// Where and when a finger went down that is sent as one gesture on release.
    press: Cell<Option<(Frac, Instant)>>,
    typed: RefCell<Zeroizing<String>>,
    typed_gen: Cell<u64>,
    scrolled: Cell<(f64, f64)>,
    scroll_gen: Cell<u64>,
}

impl AppTunnel {
    pub fn new(ctx: &Ctx, video: Rc<WirelessVideo>, physical: Rc<Physical>) -> Rc<AppTunnel> {
        let t = Rc::new_cyclic(|me: &Weak<AppTunnel>| AppTunnel {
            me: me.clone(),
            ctx: ctx.clone(),
            video,
            shaped: ShapedCamera::new(me.clone(), Session::new(ctx)),
            physical,
            refused: RefCell::default(),
            handing: Cell::new(false),
            for_sound: Cell::new(None),
            was_shaped: Cell::new(false),
            press: Cell::new(None),
            typed: RefCell::default(),
            typed_gen: Cell::new(0),
            scrolled: Cell::new((0.0, 0.0)),
            scroll_gen: Cell::new(0),
        });
        let weak = Rc::downgrade(&t);
        ctx.hub.subscribe(move |ev| {
            // One that is only about to start must not start on the next phone.
            if let (HubEvent::PhoneChanged, Some(t)) = (ev, weak.upgrade()) {
                t.handing.set(false);
                t.for_sound.set(None);
                if t.shaped.is_on() {
                    drop(t.shaped.stop());
                }
            }
        });
        t
    }

    fn later(&self, delay: Duration, f: impl FnOnce(&AppTunnel) + 'static) {
        let me = self.me.clone();
        glib::timeout_add_local_once(delay, move || {
            if let Some(t) = me.upgrade() {
                f(&t);
            }
        });
    }

    /// Sends what was typed so far (never logged).
    fn flush(&self) {
        let text = std::mem::take(&mut *self.typed.borrow_mut());
        if !text.is_empty() {
            self.video.send_text(&text);
        }
    }

    fn paste(&self) {
        self.flush();
        let Some(display) = gdk::Display::default() else { return };
        let (video, phone) = (Rc::downgrade(&self.video), self.ctx.hub.for_this_phone());
        display.clipboard().read_text_async(None::<&gio::Cancellable>, move |r| {
            if let (Ok(Some(text)), Some(v)) = (r, video.upgrade()) {
                let mut text = text.to_string();
                if phone.is_current() {
                    v.send_text(&text);
                }
                text.zeroize();
            }
        });
    }

    fn navigate(&self, kind: GestureKind) {
        self.video.send(Gesture::navigation(kind));
    }

    // ---- The camera's shape ------------------------------------------------------------------------

    pub(super) fn shaped(&self) -> &Rc<ShapedCamera> {
        &self.shaped
    }

    /// The shaped camera runs, or is being swapped for the plain one.
    fn is_shaped(&self) -> bool {
        self.shaped.is_on() || self.handing.get()
    }

    /// How the lenses are built in, when the phone told, and the last angle it told.
    pub(super) fn how_it_is_held(&self) -> (Option<(u16, u16)>, u16) {
        (self.physical.sensors(), self.physical.degrees())
    }

    pub(super) fn only_lens(&self) -> Option<bool> {
        self.physical.only_lens()
    }

    /// Why a shape can't be had in the app now.
    pub(super) fn why_no_shape(&self) -> Option<String> {
        keeps_its_shape(&self.reach()?)
    }

    /// Why a recording of the camera in the app has no sound.
    pub(super) fn why_silent(&self) -> Option<String> {
        stays_silent(&self.reach()?)
    }

    fn reach(&self) -> Option<ShapeReach> {
        let s = crate::scrcpy_ui::existing()?;
        let refused = self.refused.borrow().clone();
        Some(ShapeReach {
            adb: s.blocker().is_none() && s.stream_target().is_some(),
            sdk: self.ctx.state.with(|d| d.session.peer.as_ref().map(|p| p.sdk_int)),
            webcam: prefs::webcam_sink(&self.ctx.settings.borrow()).is_some(),
            refused: refused.filter(|r| r.0 == s.camera.aspect() && r.1 == self.ctx.hub.generation()).map(|r| r.2),
        })
    }

    fn wants_shape(&self) -> bool {
        let chosen = crate::scrcpy_ui::existing().is_some_and(|s| s.camera.aspect().is_some());
        (chosen || self.for_sound.get().is_some()) && self.why_no_shape().is_none()
    }

    /// The next recording is to have the phone's microphone, and can have it: the camera runs over adb for it, in the
    /// shape it has.
    pub(super) fn want_sound(&self) -> bool {
        let can = !self.shaped.is_on() && !self.handing.get() && self.microphone() && self.why_silent().is_none();
        if can {
            let shown = self.video.geometry().filter(|_| self.video.is_active(WirelessStreamKind::Camera));
            let chosen = crate::scrcpy_ui::get(&self.ctx).camera.aspect();
            self.for_sound.set(Some(shape_with_sound(chosen, shown.map(|g| (g.video_width, g.video_height)))));
        }
        can
    }

    pub(super) fn forget_sound(&self) {
        self.for_sound.set(None);
    }

    /// The phone app's camera sends no sound: for a recording with the microphone the one over adb takes its place,
    /// and gives it back afterwards. False: it is recorded as it is.
    pub(super) fn record_with_sound(&self) -> bool {
        let free = self.video.is_active(WirelessStreamKind::Camera) && !self.video.is_recording() && !self.video.recording_busy();
        if !free || !self.want_sound() {
            return false;
        }
        self.video.stop();
        self.was_shaped.set(true);
        self.shaped.start(CAMERA_FREE);
        self.shaped.record_when_live();
        true
    }

    /// One camera makes room for the other.
    pub(super) fn is_handing(&self) -> bool {
        self.handing.get()
    }

    /// The camera's saved settings changed. True: the shaped camera has them.
    pub(super) fn camera_settings_changed(&self) -> bool {
        self.shaped.follow();
        self.is_shaped()
    }

    /// Another shape, or another place for the picture: a running camera changes over if it has to.
    pub(super) fn camera_shape_changed(&self) {
        self.refused.take();
        if self.shaped.is_on() {
            if self.wants_shape() {
                self.shaped.follow();
            } else if !self.shaped.is_recording() {
                self.back_to_plain(false);
            }
        } else if self.video.is_active(WirelessStreamKind::Camera) && !self.video.is_recording() && self.wants_shape() {
            self.video.stop();
            self.was_shaped.set(true);
            self.shaped.start(CAMERA_FREE);
        }
    }

    /// The phone app's own camera, as soon as the lens is free. `record`: from its first picture on.
    fn back_to_plain(&self, record: bool) {
        self.handing.set(true);
        let (done, me) = (self.shaped.stop(), self.me.clone());
        glib::spawn_future_local(async move {
            done.await;
            if let Some(t) = me.upgrade().filter(|t| t.handing.replace(false)) {
                t.was_shaped.set(false);
                t.video.start_camera();
                if record {
                    t.video.record_when_live();
                }
            }
        });
    }
}

impl Around for AppTunnel {
    fn wish(&self) -> Wish {
        let s = crate::scrcpy_ui::get(&self.ctx);
        let mut options = s.camera.shaped_options();
        options.aspect_ratio = options.aspect_ratio.or(self.for_sound.get());
        Wish { options, orientation: s.camera.view().orientation }
    }

    fn prepare(&self, auto: bool) -> LocalFuture<'static, ()> {
        Box::pin(Rc::clone(&self.physical).prepare(auto))
    }

    fn at_launch(&self) -> u16 {
        self.physical.at_launch()
    }

    fn held(&self) -> u16 {
        self.physical.settled()
    }

    fn sensors(&self) -> Option<(u16, u16)> {
        self.physical.sensors()
    }

    fn recording_place(&self) -> (PathBuf, RecordFormat) {
        let s = crate::scrcpy_ui::get(&self.ctx);
        (s.camera.recording_dir(), s.camera.recording_settings().format)
    }

    fn notice(&self, text: &str) {
        self.ctx.toast(text);
    }

    fn microphone(&self) -> bool {
        crate::scrcpy_ui::get(&self.ctx).camera.recording_settings().include_microphone
    }

    fn took(&self) {
        let lent = self.for_sound.take().is_some();
        if lent && self.shaped.is_on() && !self.wants_shape() {
            self.back_to_plain(false);
        }
    }

    fn keep_last(&self, take: LastTake) {
        crate::scrcpy_ui::get(&self.ctx).camera.keep_last(take);
    }

    fn refused(&self, why: String) {
        let aspect = crate::scrcpy_ui::get(&self.ctx).camera.aspect();
        let record = self.for_sound.take().is_some();
        if record {
            self.ctx.toast(&format!("Recording without sound: {why}"));
        }
        *self.refused.borrow_mut() = Some((aspect, self.ctx.hub.generation(), why));
        // The camera itself was asked for: it shows as it is.
        self.back_to_plain(record);
    }

    fn changed(&self) {
        // Later: the caller may be in the middle of something.
        glib::idle_add_local_once(|| {
            if let Some(s) = crate::scrcpy_ui::existing() {
                s.changed.emit();
            }
        });
    }
}

/// The Android key of a desktop key that is not text.
fn special_key(k: gdk::Key, ctrl: bool) -> Option<u32> {
    use gdk::Key;
    Some(match k {
        Key::Return | Key::KP_Enter => key::ENTER,
        Key::BackSpace => key::DEL,
        Key::Delete => key::FORWARD_DEL,
        Key::Tab => key::TAB,
        Key::Up => key::DPAD_UP,
        Key::Down => key::DPAD_DOWN,
        Key::Left => key::DPAD_LEFT,
        Key::Right => key::DPAD_RIGHT,
        Key::Home => key::MOVE_HOME,
        Key::End => key::MOVE_END,
        Key::Page_Up => key::PAGE_UP,
        Key::Page_Down => key::PAGE_DOWN,
        Key::c | Key::C if ctrl => key::COPY,
        Key::x | Key::X if ctrl => key::CUT,
        _ => return None,
    })
}

/// `is_shaped` picks the camera in most of these: the shaped one, or the phone app's.
impl Tunnel for AppTunnel {
    fn phase(&self) -> TunnelPhase {
        if self.shaped.is_on() {
            return self.shaped.phase();
        }
        if self.handing.get() {
            return TunnelPhase::Starting;
        }
        match self.video.phase() {
            wv::Phase::Idle => TunnelPhase::Off,
            wv::Phase::Starting | wv::Phase::AwaitingConsent => TunnelPhase::Starting,
            wv::Phase::Streaming => TunnelPhase::Live,
            wv::Phase::Reconnecting => TunnelPhase::Lost,
        }
    }

    fn mode(&self) -> Option<StageMode> {
        if self.is_shaped() || self.was_shaped.get() {
            return Some(StageMode::Camera);
        }
        self.video.kind().map(|k| match k {
            WirelessStreamKind::Mirror => StageMode::Screen,
            WirelessStreamKind::Camera => StageMode::Camera,
        })
    }

    fn note(&self) -> Option<String> {
        (self.video.phase() == wv::Phase::AwaitingConsent).then(|| self.video.status_line()).flatten()
    }

    fn ended(&self) -> Option<String> {
        if self.was_shaped.get() {
            return self.shaped.ended();
        }
        self.video.ended()
    }

    fn picture(&self) -> Option<gdk::Paintable> {
        if self.is_shaped() {
            return self.shaped.picture();
        }
        self.video.paintable()
    }

    fn snapshot(&self) -> Option<gdk::Texture> {
        if self.is_shaped() {
            return self.shaped.snapshot();
        }
        self.video.picture()
    }

    fn stats(&self) -> Stats {
        if self.is_shaped() {
            let s = self.shaped.session().stats();
            return measured(&s.video, s.live_for.is_some_and(|t| t >= Duration::from_millis(1500)));
        }
        let v = self.video.video_stats();
        measured(&v, v.received_fps > 0.0)
    }

    fn start(&self, mode: StageMode) {
        match mode {
            StageMode::Screen => {
                self.was_shaped.set(false);
                self.video.start_mirror();
            }
            StageMode::Camera if self.is_shaped() => {}
            StageMode::Camera => {
                crate::features::start(&self.ctx).flashlight.hand_to_camera();
                let shaped = self.video.phase() == wv::Phase::Idle && self.wants_shape();
                self.was_shaped.set(shaped);
                if shaped {
                    self.shaped.start(Duration::ZERO);
                } else {
                    self.video.start_camera();
                }
            }
        }
    }

    fn apply_quality(&self) {
        // The camera applies its own (`Camera::set_view`).
        self.video.apply_mirror_quality();
    }

    fn stop(&self) {
        self.handing.set(false);
        if self.shaped.is_on() {
            self.for_sound.set(None);
            drop(self.shaped.stop());
        }
        if self.video.phase() != wv::Phase::Idle {
            self.video.stop();
        }
    }

    fn set_paused(&self, on: bool) {
        self.video.set_paused(on);
    }

    fn blocked(&self, c: Control) -> Option<String> {
        let camera = self.mode() == Some(StageMode::Camera);
        if self.is_shaped() {
            let busy = self.shaped.recording_busy() || self.handing.get();
            return match c {
                Control::Torch if self.camera().lens != 0 => Some("This lens has no light".into()),
                Control::Lens | Control::Torch | Control::Rotate if busy || self.shaped.is_recording() => Some(LOCKED.into()),
                Control::Record if busy => Some("One moment".into()),
                _ => None,
            };
        }
        let adb = self.video.can_type();
        match c {
            Control::Torch => {
                let back = self.camera().lens == 0;
                let works = self.video.camera_limits().0 && back;
                (camera && self.phase() == TunnelPhase::Live && !works).then(|| "This lens has no light".to_owned())
            }
            Control::Record if self.video.recording_busy() => Some("One moment".into()),
            _ if camera => None,
            Control::Back | Control::Home | Control::Recents => {
                let none = self.video.control() == Reach::None;
                none.then(|| "To control the phone, open Conduit › Setup on it and allow Control from the computer.".to_owned())
            }
            Control::VolumeUp | Control::VolumeDown | Control::Keyboard => (!adb).then(|| NEEDS_FULL.to_owned()),
            Control::ScreenOff | Control::Sound | Control::StayAwake => Some(NEEDS_FULL.to_owned()),
            _ => None,
        }
    }

    fn press(&self, c: Control) {
        if self.is_shaped() {
            let Some(s) = crate::scrcpy_ui::existing() else { return };
            let mut v = s.camera.view();
            match c {
                Control::Lens => return self.lens(1 - self.camera().lens.min(1)),
                Control::Torch => v.torch = !v.torch,
                Control::Rotate => v.orientation = Some(self.shaped.quarter_further()),
                _ => return,
            }
            return s.camera.set_view(v);
        }
        match c {
            Control::Back => self.navigate(GestureKind::Back),
            Control::Home => self.navigate(GestureKind::Home),
            Control::Recents => self.navigate(GestureKind::Recents),
            Control::VolumeUp => {
                self.video.send_key(key::VOLUME_UP);
            }
            Control::VolumeDown => {
                self.video.send_key(key::VOLUME_DOWN);
            }
            Control::Lens => self.video.flip_lens(),
            Control::Torch => self.video.set_torch(!self.torch()),
            Control::Rotate => {
                // From wherever gravity put it: a quarter further.
                let now = self.video.orientation().unwrap_or(0);
                self.video.set_orientation(Some((now + 90) % 360));
            }
            _ => {}
        }
    }

    fn touch(&self, t: Touch) {
        let (x, y) = (t.at.x as f32, t.at.y as f32);
        let live = self.press.get().is_none();
        match t.phase {
            TouchPhase::Down if self.video.live_touch() => self.video.touch(wv::TouchPhase::Down, x, y),
            TouchPhase::Down => self.press.set(Some((t.at, Instant::now()))),
            TouchPhase::Move if live => self.video.touch(wv::TouchPhase::Move, x, y),
            TouchPhase::Up | TouchPhase::Cancel if live => self.video.touch(wv::TouchPhase::Up, x, y),
            TouchPhase::Up => {
                if let Some((from, at)) = self.press.take() {
                    let held = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
                    self.video.send(classify_press((from.x, from.y), (t.at.x, t.at.y), held));
                }
            }
            TouchPhase::Cancel => self.press.set(None),
            TouchPhase::Move => {}
        }
    }

    fn scroll(&self, s: Scroll) {
        let Some((w, h)) = self.video.geometry().map(|g| (g.video_width, g.video_height)) else { return };
        let (x, y) = self.scrolled.get();
        self.scrolled.set((x + f64::from(s.h), y + f64::from(s.v)));
        let gen = self.scroll_gen.get() + 1;
        self.scroll_gen.set(gen);
        self.later(SCROLL_PAUSE, move |t| {
            if t.scroll_gen.get() != gen {
                return;
            }
            let (right, up) = t.scrolled.replace((0.0, 0.0));
            // One notch moves a tenth of the longer side.
            let notch = w.max(h) / 10.0;
            if let Some(g) = scroll_swipe((s.at.x, s.at.y), right * notch, -up * notch, w, h) {
                t.video.send(g);
            }
        });
    }

    fn key(&self, k: KeyInput) {
        let ctrl = k.modifiers.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = k.modifiers.contains(gdk::ModifierType::ALT_MASK);
        if k.key == gdk::Key::Escape {
            return self.navigate(GestureKind::Back);
        }
        if ctrl && matches!(k.key, gdk::Key::v | gdk::Key::V) {
            return self.paste();
        }
        if let Some(code) = special_key(k.key, ctrl) {
            self.flush();
            self.video.send_key(code);
        } else if let Some(c) = k.key.to_unicode().filter(|c| !ctrl && !alt && !c.is_control()) {
            self.typed.borrow_mut().push(c);
            let gen = self.typed_gen.get() + 1;
            self.typed_gen.set(gen);
            self.later(TYPE_PAUSE, move |t| {
                if t.typed_gen.get() == gen {
                    t.flush();
                }
            });
        }
    }

    fn torch(&self) -> bool {
        if self.is_shaped() {
            let s = crate::scrcpy_ui::existing();
            return s.is_some_and(|s| s.camera.view().torch && s.camera.facing() == CameraFacing::Back);
        }
        self.video.camera_state().2
    }

    fn camera(&self) -> Camera {
        if self.is_shaped() {
            let s = crate::scrcpy_ui::get(&self.ctx);
            let zoom = s.camera.view().zoom;
            return Camera {
                lens: usize::from(s.camera.facing() == CameraFacing::Front),
                zoom,
                zoom_range: (1.0, ZOOM.max(zoom)),
                ..Camera::default()
            };
        }
        let (lens, zoom, _) = self.video.camera_state();
        let live = self.phase() == TunnelPhase::Live;
        Camera {
            lens: usize::from(lens == WirelessLens::Front),
            zoom,
            zoom_range: (1.0, if live { self.video.camera_limits().1 } else { 1.0 }),
            ..Camera::default()
        }
    }

    fn zoom(&self, z: f64) {
        if self.is_shaped() {
            let s = crate::scrcpy_ui::get(&self.ctx);
            return s.camera.set_view(prefs::CameraView { zoom: z, ..s.camera.view() });
        }
        self.video.set_zoom(z);
    }

    fn turn(&self) -> u16 {
        self.shaped.turn()
    }

    fn way(&self) -> StreamRoute {
        self.shaped.session().route().filter(|_| self.is_shaped()).unwrap_or(StreamRoute::Tunnel)
    }

    fn lens(&self, i: usize) {
        let facing = if i == 0 { CameraFacing::Back } else { CameraFacing::Front };
        if let Some(s) = crate::scrcpy_ui::existing() {
            s.camera.set_facing(facing);
        }
    }

    fn feeds_webcam(&self) -> bool {
        self.video.feeds_webcam()
    }

    fn recording(&self) -> Option<Recording> {
        if self.is_shaped() {
            return self.shaped.recording();
        }
        self.video.recording_progress().map(|(seconds, bytes)| Recording { seconds, bytes })
    }

    fn toggle_recording(&self) {
        if self.is_shaped() {
            return self.shaped.toggle_recording();
        }
        self.video.toggle_recording();
    }

    fn recording_soon(&self) -> bool {
        self.handing.get() || self.shaped.recording_busy() || self.video.recording_busy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("conduit-mirror-shot-{}", std::process::id()));
        assert_eq!(save_png(&dir, "Screen", "t", b"x").as_deref(), Some("Screen t.png"));
        assert_eq!(save_png(&dir, "Screen", "t", b"x").as_deref(), Some("Screen t 2.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn numbers_are_upright_and_wait_for_a_second() {
        let f = video::VideoFormat { width: 2400, height: 1080, rotation: 90 };
        let v = video::Stats { format: Some(f), presented_fps: 59.7, kbps: 8000, ..Default::default() };
        assert_eq!(measured(&v, false), Stats { size: Some((1080, 2400)), fps: None, mbps: None, delay_ms: None });
        assert_eq!(measured(&v, true).mbps, Some(8.0));
    }

    #[test]
    fn keys_that_are_not_text() {
        assert_eq!(special_key(gdk::Key::Return, false), Some(key::ENTER));
        assert_eq!(special_key(gdk::Key::c, true), Some(key::COPY));
        assert_eq!(special_key(gdk::Key::c, false), None);
    }
}
