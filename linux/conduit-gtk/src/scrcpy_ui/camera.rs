//! Phone camera through scrcpy (port of CameraController.swift and CameraRecordingController.swift):
//! a preview window, the Linux-only webcam sink (`--v4l2-sink=/dev/videoN` on a v4l2loopback
//! device, so any app can use the phone camera), and recordings to MP4 or MKV with or without the
//! phone microphone.
//!
//! One camera session at a time (`SessionKey::Camera`). Starting or stopping a recording
//! relaunches the session with or without `--record`; the session manager waits for the phone's
//! camera to be released between the two. A finished recording is checked on disk
//! (`recording::check_file`) before it is reported as saved. File names and folders are shown in
//! the UI only, never logged.

use super::camera_aspect;
use super::prefs;
use super::recording::{self, RecordingCheck};
use super::Scrcpy;
use crate::client::ForPhone;
use crate::mirror::last_take::LastTake;
use crate::ui::Ctx;
use conduit_scrcpy::camera::{self as cam, CameraRecordingSettings, CivilTime};
use conduit_scrcpy::config::{window_title, CameraAspectRatio, CameraFacing, CameraOptions, RecordFormat, RecordOptions};
use conduit_scrcpy::{ScrcpyConfig, ScrcpyMode, SessionKey};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Instant;

/// The recording in progress.
#[derive(Debug, Clone)]
pub struct Take {
    pub path: PathBuf,
    pub format: RecordFormat,
    pub started: Instant,
    /// Bytes on disk at the last tick.
    pub bytes: u64,
}

/// What the session should look like.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPlan {
    pub facing: CameraFacing,
    pub sink: Option<PathBuf>,
    pub show_window: bool,
    pub record: Option<RecordOptions>,
    /// Zoom, torch and quality remembered from the camera view (shared with the in-app view).
    pub view: prefs::CameraView,
    pub aspect: Option<CameraAspectRatio>,
    /// The turn for Orientation "Auto". A scrcpy window keeps it until its next start.
    pub upright: u16,
}

/// Camera options for a plan. Without a sink or a recording the window is always shown (scrcpy
/// needs at least one output).
pub fn camera_options(plan: &CameraPlan) -> CameraOptions {
    let has_output = plan.sink.is_some() || plan.record.is_some();
    let zoom = plan.view.zoom;
    CameraOptions {
        facing: plan.facing,
        aspect_ratio: plan.aspect,
        max_size: Some(u32::from(plan.view.quality.max_edge())),
        zoom: (zoom.is_finite() && zoom > 1.0).then_some(zoom),
        fps: None,
        bit_rate: Some(plan.view.quality.bitrate_bps()),
        torch: plan.view.torch,
        capture_orientation: plan.view.orientation.unwrap_or(plan.upright),
        render_driver: None,
        audio_enabled: false,
        record: plan.record.clone(),
        v4l2_sink: plan.sink.clone(),
        show_window: plan.show_window || !has_output,
    }
}

/// The message shown after a recording ends.
pub fn saved_warning(check: RecordingCheck, killed: bool, file: &str) -> Option<String> {
    match check {
        RecordingCheck::Missing | RecordingCheck::Empty => None,
        RecordingCheck::Incomplete { .. } => {
            Some(format!("{file} may be incomplete: the recording ended too early."))
        }
        RecordingCheck::Complete { .. } if killed => {
            Some(format!("{file} was saved, but the recorder had to be stopped. Check that it plays."))
        }
        RecordingCheck::Complete { .. } => None,
    }
}

/// The microphone and the camera counted by two clocks of the phone, which only a patched scrcpy puts right: the
/// file says it is hours long.
pub fn broken_timeline(seconds: f64, watched: f64, file: &str) -> Option<String> {
    (watched > 0.0 && seconds > watched + 60.0).then(|| {
        format!("{file} has a broken timeline on this phone. Record in Conduit's own view, or with the microphone off.")
    })
}

pub struct Camera {
    ctx: Ctx,
    owner: Weak<Scrcpy>,
    me: Weak<Camera>,
    take: RefCell<Option<Take>>,
    last_error: RefCell<Option<String>>,
    /// The last finished recording of either camera, to open it.
    last_take: RefCell<Option<LastTake>>,
    /// A relaunch (record start/stop, lens change) is in progress.
    switching: Cell<bool>,
    /// The preview was running before the recording; it comes back afterwards.
    preview_after: RefCell<Option<ForPhone>>,
    ticker: RefCell<Option<glib::SourceId>>,
    /// The last stop needed SIGKILL.
    killed: Cell<bool>,
}

impl Camera {
    pub fn new(ctx: &Ctx, owner: Weak<Scrcpy>) -> Rc<Camera> {
        Rc::new_cyclic(|me| Camera {
            ctx: ctx.clone(),
            owner,
            me: me.clone(),
            take: RefCell::new(None),
            last_error: RefCell::new(None),
            last_take: RefCell::new(None),
            switching: Cell::new(false),
            preview_after: RefCell::new(None),
            ticker: RefCell::new(None),
            killed: Cell::new(false),
        })
    }

    fn emit(&self) {
        if let Some(o) = self.owner.upgrade() {
            o.changed.emit();
        }
    }

    // ---- State ------------------------------------------------------------------------------

    pub fn is_running(&self) -> bool {
        self.owner.upgrade().is_some_and(|o| o.is_running(&SessionKey::Camera))
    }

    pub fn is_busy(&self) -> bool {
        self.switching.get()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.borrow().clone()
    }

    pub fn last_take(&self) -> Option<LastTake> {
        self.last_take.borrow().clone()
    }

    pub fn keep_last(&self, take: LastTake) {
        *self.last_take.borrow_mut() = Some(take);
        self.emit();
    }

    /// The chosen lens, or the only one the phone has.
    pub fn facing(&self) -> CameraFacing {
        match crate::mirror::only_lens() {
            Some(true) => CameraFacing::Front,
            Some(false) => CameraFacing::Back,
            None => prefs::camera_facing(&self.ctx.settings.borrow().extra),
        }
    }

    pub fn recording_settings(&self) -> CameraRecordingSettings {
        prefs::recording_settings(&self.ctx.settings.borrow().extra)
    }

    pub fn recording_dir(&self) -> PathBuf {
        prefs::recording_dir(&self.recording_settings())
    }

    fn plan(&self, record: Option<RecordOptions>) -> CameraPlan {
        let s = self.ctx.settings.borrow();
        let (facing, sink) = (self.facing(), prefs::webcam_sink(&s));
        CameraPlan {
            // A webcam's picture is wide, as the lens gives it.
            upright: if sink.is_some() { 0 } else { crate::mirror::camera_angle(facing == CameraFacing::Front) },
            facing,
            sink,
            show_window: prefs::camera_show_window(&s.extra),
            record,
            view: prefs::camera_view(&s.extra),
            aspect: camera_aspect::read(&s.extra),
        }
    }

    // ---- Options ----------------------------------------------------------------------------

    /// A lens change applies at once when the camera runs (and no recording is in progress).
    pub fn set_facing(&self, f: CameraFacing) {
        if self.facing() == f {
            return;
        }
        if crate::mirror::only_lens().is_some() {
            self.ctx.toast(if f == CameraFacing::Front { "This phone has no front camera" } else { "This phone has no back camera" });
            self.emit();
            return;
        }
        self.ctx.update_settings(move |s| prefs::write_camera_facing(&mut s.extra, f));
        if crate::mirror::camera_settings_changed() {
            // It starts again with the other lens.
        } else if let Some(w) = self.in_app() {
            // flip_lens saves the same key; the setting above already holds the new lens.
            w.flip_lens();
        } else if self.is_running() && self.take.borrow().is_none() {
            self.relaunch(None);
        }
        self.emit();
    }

    pub fn aspect(&self) -> Option<CameraAspectRatio> {
        camera_aspect::read(&self.ctx.settings.borrow().extra)
    }

    /// A running scrcpy camera (not recording) starts again in the new shape.
    pub fn set_aspect(&self, aspect: Option<CameraAspectRatio>) {
        if self.aspect() == aspect {
            return;
        }
        self.ctx.update_settings(move |s| camera_aspect::write(&mut s.extra, aspect));
        crate::mirror::camera_shape_changed();
        if self.in_app().is_none() && self.is_running() && self.take.borrow().is_none() {
            self.relaunch(None);
        }
        self.emit();
    }

    /// The saved settings for the camera in the app, whose output is the page. It fills in the angle itself.
    pub fn shaped_options(&self) -> CameraOptions {
        let o = camera_options(&CameraPlan { sink: None, show_window: false, ..self.plan(None) });
        CameraOptions { capture_orientation: 0, ..o }
    }

    pub fn view(&self) -> prefs::CameraView {
        prefs::camera_view(&self.ctx.settings.borrow().extra)
    }

    /// Zoom, torch, quality or orientation from the Mirror page's camera controls: remembered for both
    /// camera routes; a running scrcpy camera (not recording) relaunches with it, a running
    /// in-app camera applies it live.
    pub fn set_view(&self, v: prefs::CameraView) {
        if self.view() == v {
            return;
        }
        self.ctx.update_settings(move |s| prefs::write_camera_view(&mut s.extra, &v));
        if crate::mirror::camera_settings_changed() {
            // The light at once, the rest with a new start.
        } else if let Some(w) = self.in_app() {
            w.set_zoom(v.zoom);
            w.set_torch(v.torch);
            w.set_camera_quality(v.quality);
            w.set_orientation(v.orientation);
        } else if self.is_running() && self.take.borrow().is_none() {
            self.relaunch(None);
        }
        self.emit();
    }

    /// The in-app camera view while it streams (its own recorder and controls apply).
    fn in_app(&self) -> Option<Rc<crate::wireless_video::WirelessVideo>> {
        crate::wireless_video::existing().filter(|v| v.is_active(conduit_ffi::WirelessStreamKind::Camera))
    }

    pub fn set_recording_settings(&self, r: CameraRecordingSettings) {
        self.ctx.update_settings(move |s| prefs::write_recording_settings(&mut s.extra, &r));
        self.emit();
    }

    /// Webcam sink choice (`None` turns the webcam off). Applies at once to a running preview.
    pub fn set_sink(&self, sink: Option<PathBuf>) {
        let value = sink.map(|p| p.display().to_string());
        self.ctx.update_settings(move |s| s.camera_v4l2_sink = value);
        if let Some(v) = self.in_app() {
            v.follow_webcam();
        }
        crate::mirror::camera_shape_changed();
        if self.is_running() && self.take.borrow().is_none() {
            self.relaunch(None);
        }
        self.emit();
    }

    pub fn set_show_window(&self, on: bool) {
        self.ctx.update_settings(move |s| prefs::write_camera_show_window(&mut s.extra, on));
        if self.is_running() && self.take.borrow().is_none() {
            self.relaunch(None);
        }
        self.emit();
    }

    // ---- Preview ----------------------------------------------------------------------------

    pub fn toggle(&self) {
        if self.is_running() {
            self.stop();
        } else if self.owner.upgrade().is_some_and(|o| o.camera_in_app()) {
            crate::mirror::toggle_camera(&self.ctx);
        } else {
            self.start();
        }
    }

    pub fn start(&self) {
        crate::features::start(&self.ctx).flashlight.hand_to_camera();
        self.launch(None, |_| {});
    }

    /// Stops the camera; a recording in progress is finished and checked.
    pub fn stop(&self) {
        let Some(o) = self.owner.upgrade() else { return };
        self.preview_after.replace(None);
        let me = self.me.clone();
        o.stop_then(SessionKey::Camera, move |outcome| {
            if let Some(c) = me.upgrade() {
                c.killed.set(outcome == conduit_scrcpy::StopOutcome::Killed);
                c.emit();
            }
        });
    }

    fn launch(&self, record: Option<RecordOptions>, done: impl FnOnce(bool) + 'static) {
        let Some(o) = self.owner.upgrade() else { return done(false) };
        if let Some(why) = o.scrcpy_blocker() {
            *self.last_error.borrow_mut() = Some(why);
            self.emit();
            return done(false);
        }
        let Some(serial) = o.stream_target() else { return done(false) };
        let plan = self.plan(record);
        let config = ScrcpyConfig::new(ScrcpyMode::Camera(camera_options(&plan))).with_title(window_title::CAMERA);
        *self.last_error.borrow_mut() = None;
        let me = self.me.clone();
        let show = camera_options(&plan).show_window;
        let shape = camera_aspect::window_aspect(plan.aspect);
        o.start_session(SessionKey::Camera, config, serial, move |r| {
            let Some(c) = me.upgrade() else { return };
            let ok = r.is_ok();
            match r {
                // A floating window of the picture's shape, centred.
                Ok(pid) if show => {
                    let ctx = c.ctx.clone();
                    let place = move |pid| super::float_scrcpy_window(&ctx, window_title::CAMERA, pid, None, shape);
                    if let Some(o) = c.owner.upgrade() {
                        o.opened(SessionKey::Camera, pid, place);
                    }
                }
                Ok(_) => {}
                Err(e) => *c.last_error.borrow_mut() = Some(format!("The camera did not start: {e}")),
            }
            c.emit();
            done(ok);
        });
        self.emit();
    }

    /// Stops the session and starts it again with `record`.
    fn relaunch(&self, record: Option<RecordOptions>) {
        let Some(o) = self.owner.upgrade() else { return };
        if self.switching.get() {
            return;
        }
        self.switching.set(true);
        self.emit();
        let (me, phone) = (self.me.clone(), self.ctx.hub.for_this_phone());
        o.stop_then(SessionKey::Camera, move |_| {
            let Some(c) = me.upgrade() else { return };
            if !phone.is_current() {
                // Never the next phone's camera.
                c.switching.set(false);
                c.abandon_take();
                return c.emit();
            }
            let (me2, lens) = (c.me.clone(), c.facing());
            c.launch(record, move |ok| {
                if let Some(c) = me2.upgrade() {
                    c.switching.set(false);
                    c.emit();
                    // Switched back while it was starting.
                    if ok && c.facing() != lens && c.take.borrow().is_none() {
                        c.relaunch(None);
                    }
                }
            });
        });
    }

    // ---- Recording --------------------------------------------------------------------------

    pub fn is_recording(&self) -> bool {
        self.take.borrow().is_some()
            || self.in_app().is_some_and(|v| v.is_recording())
            || crate::mirror::shaped_camera().is_some_and(|c| c.is_recording())
    }

    /// Whether [`Self::toggle_recording`] can start one, given that a camera can be shown at all.
    pub fn can_record(&self) -> bool {
        let Some(o) = self.owner.upgrade() else { return false };
        self.in_app().is_some()
            || (!self.is_running() && o.camera_in_app())
            || (!self.switching.get() && o.scrcpy_blocker().is_none())
    }

    pub fn toggle_recording(&self) {
        if let Some(c) = crate::mirror::shaped_camera() {
            return c.toggle_recording();
        }
        if crate::mirror::camera_changes_over() {
            return;
        }
        // The in-app camera records itself (no relaunch, no scrcpy needed), but for the phone's microphone.
        if let Some(v) = self.in_app() {
            if v.is_recording() || !crate::mirror::record_with_sound() {
                v.toggle_recording();
            }
            return;
        }
        let off = !self.is_running() && self.take.borrow().is_none();
        if off && self.owner.upgrade().is_some_and(|o| o.camera_in_app()) {
            // Camera off and its route is the in-app view: start it and record once live.
            return crate::mirror::record_camera(&self.ctx);
        }
        if self.is_recording() {
            self.stop_recording();
        } else {
            self.start_recording();
        }
    }

    /// "Record Phone Camera" of the tray: the camera that is shown in the app, or else scrcpy's.
    pub fn record_from_tray(&self) {
        // The menu may be older than a recording.
        if self.is_recording() || crate::mirror::camera_changes_over() {
            return;
        }
        if crate::mirror::shaped_camera().is_some() || self.in_app().is_some() {
            self.toggle_recording();
        } else {
            self.start_recording();
        }
    }

    /// Picks a new file in the recording folder (created 0700 if missing) off the main thread,
    /// then relaunches the camera with `--record`.
    pub fn start_recording(&self) {
        if self.is_recording() || self.switching.get() {
            return;
        }
        if let Some(why) = self.owner.upgrade().and_then(|o| o.scrcpy_blocker()) {
            // Recording goes through scrcpy; the in-app camera over the tunnel can only snapshot.
            let tunnel = self.ctx.state.with(|d| d.is_active());
            *self.last_error.borrow_mut() = Some(if tunnel {
                format!("To record, plug in the cable or turn on Screen over Wi-Fi. Without them the camera only shows here and takes photos. {why}")
            } else {
                why
            });
            self.emit();
            return;
        }
        let settings = self.recording_settings();
        let dir = prefs::recording_dir(&settings);
        let format = settings.format;
        let audio = settings.include_microphone;
        let (me, phone) = (self.me.clone(), self.ctx.hub.for_this_phone());
        self.ctx.hub.spawn_blocking(
            move || pick_file(&dir, format),
            move |r: Result<PathBuf, String>| {
                let Some(c) = me.upgrade().filter(|_| phone.is_current()) else { return };
                let path = match r {
                    Ok(p) => p,
                    Err(e) => {
                        *c.last_error.borrow_mut() = Some(e);
                        c.emit();
                        return;
                    }
                };
                c.preview_after.replace(c.is_running().then_some(phone));
                *c.take.borrow_mut() =
                    Some(Take { path: path.clone(), format, started: Instant::now(), bytes: 0 });
                c.start_ticking();
                let record = RecordOptions { path, format: Some(format), audio };
                if c.is_running() {
                    c.relaunch(Some(record));
                } else {
                    crate::features::start(&c.ctx).flashlight.hand_to_camera();
                    c.switching.set(true);
                    let me = c.me.clone();
                    c.launch(Some(record), move |ok| {
                        if let Some(c) = me.upgrade() {
                            c.switching.set(false);
                            if !ok {
                                c.abandon_take();
                            }
                            c.emit();
                        }
                    });
                }
            },
        );
    }

    /// Ends the recording, whichever camera makes it (scrcpy gets a SIGINT and writes the MP4 index), then
    /// checks the file.
    pub fn stop_recording(&self) {
        if let Some(c) = crate::mirror::shaped_camera().filter(|c| c.is_recording()) {
            return c.toggle_recording();
        }
        if let Some(v) = self.in_app().filter(|v| v.is_recording()) {
            return v.stop_recording();
        }
        if !self.is_recording() {
            return;
        }
        let Some(o) = self.owner.upgrade() else { return };
        let me = self.me.clone();
        o.stop_then(SessionKey::Camera, move |outcome| {
            if let Some(c) = me.upgrade() {
                c.killed.set(outcome == conduit_scrcpy::StopOutcome::Killed);
                // `session_exited` finishes the take; NotRunning means it already ended.
                if outcome == conduit_scrcpy::StopOutcome::NotRunning {
                    c.finish_take();
                }
            }
        });
    }

    /// The camera session is gone (asked for or not).
    pub fn session_exited(&self, requested: bool, code: Option<i32>) {
        if self.switching.get() && requested {
            // A relaunch stops the old session on purpose.
            return;
        }
        if !requested && code != Some(0) {
            *self.last_error.borrow_mut() = self
                .owner
                .upgrade()
                .and_then(|o| o.exit_message(&SessionKey::Camera))
                .or_else(|| Some("The camera stopped unexpectedly.".into()));
        }
        if self.take.borrow().is_some() {
            self.finish_take();
        } else {
            self.emit();
        }
    }

    fn abandon_take(&self) {
        self.stop_ticking();
        if let Some(t) = self.take.borrow_mut().take() {
            // Remove the empty file scrcpy may have created.
            let path = t.path;
            self.ctx.hub.spawn_blocking(
                move || {
                    if std::fs::metadata(&path).is_ok_and(|m| m.len() == 0) {
                        let _ = std::fs::remove_file(&path);
                    }
                },
                |_| {},
            );
        }
    }

    /// Checks the finished file off the main thread, reports it, and brings the preview back.
    fn finish_take(&self) {
        self.stop_ticking();
        let Some(t) = self.take.borrow_mut().take() else { return };
        let killed = self.killed.get();
        let watched = t.started.elapsed().as_secs_f64();
        let me = self.me.clone();
        let path = t.path.clone();
        let format = t.format;
        self.ctx.hub.spawn_blocking(
            move || {
                let check = recording::check_file(&path, format);
                if check == RecordingCheck::Empty {
                    let _ = std::fs::remove_file(&path);
                }
                (check, LastTake::of(&path, check, watched))
            },
            move |(check, last)| {
                let Some(c) = me.upgrade() else { return };
                let length = last.as_ref().map_or(0.0, LastTake::seconds);
                if last.is_some() {
                    *c.last_take.borrow_mut() = last;
                }
                let file = t.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match check {
                    RecordingCheck::Missing | RecordingCheck::Empty => {
                        let prior = c.last_error.borrow_mut().take();
                        *c.last_error.borrow_mut() = Some(match prior {
                            Some(p) => format!("Nothing was recorded. {p}"),
                            None => "Nothing was recorded.".into(),
                        });
                    }
                    _ => {
                        let line = saved_warning(check, killed, &file).or_else(|| broken_timeline(length, watched, &file));
                        c.ctx.toast(&line.unwrap_or_else(|| recording::saved_line(&t.path, check)));
                    }
                }
                // The recording may have ended because another phone took over: not its camera.
                let preview = c.preview_after.take().is_some_and(|p| p.is_current());
                c.emit();
                if preview && !c.is_running() {
                    // Not a new start: its light stays as it was.
                    c.launch(None, |_| {});
                }
            },
        );
    }

    fn start_ticking(&self) {
        self.stop_ticking();
        let me = self.me.clone();
        let id = glib::timeout_add_seconds_local(1, move || {
            let Some(c) = me.upgrade() else { return glib::ControlFlow::Break };
            let path = match c.take.borrow().as_ref() {
                Some(t) => t.path.clone(),
                None => return glib::ControlFlow::Break,
            };
            // One stat per second; the size is the only thing read.
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if let Some(t) = c.take.borrow_mut().as_mut() {
                t.bytes = bytes;
            }
            c.emit();
            glib::ControlFlow::Continue
        });
        *self.ticker.borrow_mut() = Some(id);
    }

    fn stop_ticking(&self) {
        if let Some(id) = self.ticker.borrow_mut().take() {
            id.remove();
        }
    }

    /// The recording in progress: seconds since it started and bytes on disk at the last tick.
    pub fn take_progress(&self) -> Option<(f64, u64)> {
        if let Some(t) = self.take.borrow().as_ref() {
            return Some((t.started.elapsed().as_secs_f64(), t.bytes));
        }
        if let Some(r) = crate::mirror::shaped_camera().and_then(|c| c.recording()) {
            return Some((r.seconds, r.bytes));
        }
        self.in_app().and_then(|v| v.recording_progress())
    }
}

/// Creates `dir` (0700 when new) and picks a free `Conduit-Camera-<time>.<ext>` in it.
pub fn pick_file(dir: &Path, format: RecordFormat) -> Result<PathBuf, String> {
    pick_named(dir, format, true)
}

/// The same; a recording of the phone's screen is called `Conduit-Screen-<time>.<ext>`.
pub fn pick_named(dir: &Path, format: RecordFormat, camera: bool) -> Result<PathBuf, String> {
    let named = |n: &str| if camera { n.to_owned() } else { n.replacen("Camera", "Screen", 1) };
    let now = ready(dir)?;
    let path = cam::file_name(&now, format, |n| dir.join(named(n)).exists())
        .map(|n| dir.join(named(&n)))
        .ok_or_else(|| no_name(dir))?;
    if !conduit_scrcpy::command::is_valid_record_path(&path) {
        return Err("This folder's name can't be used for a recording. Choose another folder.".into());
    }
    Ok(path)
}

/// The sound of a call: `Conduit-Call-<time>.<ext>`.
pub fn pick_call(dir: &Path, ext: &str) -> Result<PathBuf, String> {
    let name = cam::base_name(&ready(dir)?).replacen("Camera", "Call", 1);
    std::iter::once(format!("{name}.{ext}"))
        .chain((2..=99).map(|n| format!("{name}-{n}.{ext}")))
        .map(|n| dir.join(n))
        .find(|p| !p.exists())
        .ok_or_else(|| no_name(dir))
}

fn no_name(dir: &Path) -> String {
    format!("Could not pick a new file name in {}.", prefs::display_path(dir))
}

/// The folder is there now, and the time for a name.
fn ready(dir: &Path) -> Result<CivilTime, String> {
    if dir.exists() && !dir.is_dir() {
        return Err(format!("{} is a file, not a folder.", prefs::display_path(dir)));
    }
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", prefs::display_path(dir)))?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    CivilTime::now_local().ok_or_else(|| "Could not read the local time.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_needs_an_output() {
        let plan = CameraPlan { facing: CameraFacing::Front, sink: None, show_window: false, record: None, view: prefs::CameraView::default(), aspect: None, upright: 0 };
        let o = camera_options(&plan);
        assert!(o.show_window, "no sink and no recording: the window stays");
        let plan = CameraPlan { sink: Some(PathBuf::from("/dev/video9")), ..plan };
        let o = camera_options(&plan);
        assert!(!o.show_window);
        assert_eq!(o.v4l2_sink.as_deref(), Some(Path::new("/dev/video9")));
        assert_eq!(o.facing, CameraFacing::Front);
    }

    #[test]
    fn a_locked_angle_wins_over_the_way_the_phone_is_held() {
        let mut plan = CameraPlan {
            facing: CameraFacing::Back,
            sink: None,
            show_window: true,
            record: None,
            view: prefs::CameraView::default(),
            aspect: None,
            upright: 90,
        };
        assert_eq!(camera_options(&plan).capture_orientation, 90);
        plan.view.orientation = Some(180);
        assert_eq!(camera_options(&plan).capture_orientation, 180);
    }

    #[test]
    fn camera_argv_carries_the_sink_and_record() {
        let plan = CameraPlan {
            facing: CameraFacing::Back,
            sink: Some(PathBuf::from("/dev/video9")),
            show_window: true,
            record: Some(RecordOptions {
                path: PathBuf::from("/home/u/Videos/Conduit/Conduit-Camera-2026-12-18-101010.mkv"),
                format: Some(RecordFormat::Mkv),
                audio: true,
            }),
            view: prefs::CameraView { zoom: 2.0, torch: true, quality: prefs::CameraQuality::FullHd, orientation: None },
            aspect: Some(CameraAspectRatio::SIXTEEN_BY_NINE),
            upright: 0,
        };
        let cfg = ScrcpyConfig::new(ScrcpyMode::Camera(camera_options(&plan))).with_serial("10AD5F1E2B");
        let argv = conduit_scrcpy::arguments(&cfg).expect("argv");
        assert!(argv.iter().any(|a| a == "--v4l2-sink=/dev/video9"));
        assert!(argv.iter().any(|a| a.starts_with("--record=")));
        assert!(!argv.iter().any(|a| a == "--no-window"));
        // The remembered view settings reach scrcpy.
        for want in ["--camera-ar=16:9", "--camera-zoom=2", "--camera-torch", "--max-size=1920", "--video-bit-rate=10000000"] {
            assert!(argv.iter().any(|a| a == want), "{want} in {argv:?}");
        }
    }

    #[test]
    fn warnings() {
        assert!(saved_warning(RecordingCheck::Incomplete { bytes: 9 }, false, "a.mp4")
            .is_some_and(|w| w.contains("incomplete")));
        assert!(saved_warning(RecordingCheck::Complete { bytes: 9 }, true, "a.mp4").is_some());
        assert!(saved_warning(RecordingCheck::Complete { bytes: 9 }, false, "a.mp4").is_none());
        assert!(broken_timeline(25_000.0, 12.0, "a.mp4").is_some_and(|w| w.starts_with("a.mp4")));
        assert!(broken_timeline(13.0, 12.0, "a.mp4").is_none());
    }

    #[test]
    fn pick_file_makes_the_folder_and_a_fresh_name() {
        let dir = std::env::temp_dir().join(format!("conduit-cam-pick-{}", std::process::id())).join("rec");
        let p = pick_file(&dir, RecordFormat::Mp4).expect("path");
        assert!(dir.is_dir());
        assert!(p.extension().is_some_and(|e| e == "mp4"));
        std::fs::write(&p, b"x").expect("write");
        let q = pick_file(&dir, RecordFormat::Mp4).expect("path");
        assert_ne!(p, q);
        let file = dir.parent().expect("parent").join("file");
        std::fs::write(&file, b"x").expect("write");
        assert!(pick_file(&file, RecordFormat::Mp4).is_err());
        let _ = std::fs::remove_dir_all(dir.parent().expect("parent"));
    }
}
