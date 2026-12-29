//! The camera in the shape the user chose, inside the app. The phone app's own stream has no field for a
//! shape, scrcpy's server does (`camera_ar`), so this one runs over adb like the full view. No input goes to it,
//! only the light; the lens, the quality and the zoom start it again with the last picture kept.
//!
//! It is also the camera that can be recorded with the phone's microphone, which the phone app's stream doesn't
//! carry: the microphone is only open while a recording is wanted.

use super::controller::{after, TunnelPhase};
use super::last_take::LastTake;
use super::model::Recording;
use super::physical::{capture_angle, upright_turn};
use crate::embed::{Cause, Ended, Session, SessionOptions, State};
use crate::scrcpy_ui::camera::pick_named;
use crate::scrcpy_ui::recording::{check_file, saved_line, RecordingCheck};
use crate::wireless_video::recorder::{Recorder, Spec};
use conduit_scrcpy::config::{CameraAspectRatio, CameraFacing, CameraOptions, RecordFormat};
use conduit_scrcpy::pcmode_session::LocalFuture;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Android's first version that gives a camera to scrcpy's server.
const FIRST_SDK: u32 = 31;
/// A dragged zoom starts the camera once, not at every step.
const REST: Duration = Duration::from_millis(300);
const TICK: Duration = Duration::from_secs(1);

/// What decides whether the chosen shape can be had.
#[derive(Debug, Clone, Default)]
pub struct Reach {
    pub adb: bool,
    /// The phone's Android API level, when it is known.
    pub sdk: Option<u32>,
    pub webcam: bool,
    /// Why this shape did not start before.
    pub refused: Option<String>,
}

/// Why the camera in the app keeps its own shape; `None`: it can take the chosen one.
pub fn keeps_its_shape(r: &Reach) -> Option<String> {
    if r.webcam {
        return Some("The camera keeps its own shape while it is your webcam from here.".into());
    }
    if !r.adb {
        return Some("A shape needs the cable or Screen over Wi-Fi. Until then the camera keeps its own.".into());
    }
    if r.sdk.is_some_and(|s| s < FIRST_SDK) {
        return Some("A shape needs Android 12 or newer on the phone. The camera keeps its own.".into());
    }
    r.refused.as_ref().map(|why| format!("The camera keeps its own shape, because this one did not start: {why}"))
}

/// Why a recording of the camera in the app has no sound; `None`: it can have the phone's microphone.
pub fn stays_silent(r: &Reach) -> Option<String> {
    if r.webcam {
        return Some("Without sound while the camera is your webcam from here.".into());
    }
    if !r.adb {
        return Some("The microphone needs the cable or Screen over Wi-Fi. Until then recordings have no sound.".into());
    }
    if r.sdk.is_some_and(|s| s < FIRST_SDK) {
        return Some("The microphone needs Android 12 or newer on the phone.".into());
    }
    r.refused.as_ref().map(|why| format!("Without sound, because the camera did not start with it: {why}"))
}

/// The shape of a camera that only runs here for its microphone: the one on show, so the picture stays as it was.
/// The phone app takes 16:9 where the lens has it, else 4:3.
pub fn shape_with_sound(chosen: Option<CameraAspectRatio>, shown: Option<(f64, f64)>) -> CameraAspectRatio {
    let classic = shown.is_some_and(|(w, h)| h.min(w) > 0.0 && (w.max(h) / w.min(h) - 4.0 / 3.0).abs() < 0.1);
    chosen.unwrap_or(if classic { CameraAspectRatio::FOUR_BY_THREE } else { CameraAspectRatio::SIXTEEN_BY_NINE })
}

/// The saved settings of the camera. The angle in `options` is filled in here.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub options: CameraOptions,
    /// `None` is Auto.
    pub orientation: Option<u16>,
}

impl Wish {
    fn front(&self) -> bool {
        self.options.facing == CameraFacing::Front
    }

    /// The same but for the light, which needs no new start.
    fn same_picture(&self, other: &Wish) -> bool {
        let light = CameraOptions { torch: other.options.torch, ..self.options.clone() };
        light == other.options && self.orientation == other.orientation
    }
}

/// The app around it.
pub trait Around {
    fn wish(&self) -> Wish;
    /// Asks the phone how its lenses are built in and how it is held; ends soon either way.
    fn prepare(&self, auto: bool) -> LocalFuture<'static, ()>;
    /// How the phone is held, for a picture that begins now.
    fn at_launch(&self) -> u16;
    fn held(&self) -> u16;
    fn sensors(&self) -> Option<(u16, u16)>;
    fn recording_place(&self) -> (PathBuf, RecordFormat);
    /// Recordings are to have the phone's microphone.
    fn microphone(&self) -> bool;
    fn notice(&self, text: &str);
    fn keep_last(&self, take: LastTake);
    /// Nothing is recorded any more, and nothing waits to be.
    fn took(&self);
    /// It never showed a picture.
    fn refused(&self, why: String);
    fn changed(&self);
}

struct Take {
    path: PathBuf,
    format: RecordFormat,
    started: Instant,
    recorder: Arc<Recorder>,
}

pub struct ShapedCamera {
    me: Weak<ShapedCamera>,
    around: Weak<dyn Around>,
    session: Rc<Session>,
    /// From the start to the stop, also while the phone is still being asked.
    on: Cell<bool>,
    begun: Cell<bool>,
    /// There was a picture since the start.
    seen: Cell<bool>,
    /// The light was switched while there was no connection to say so.
    light_due: Cell<bool>,
    gen: Cell<u64>,
    /// What the session was started with.
    launched: RefCell<Option<Wish>>,
    /// The lens and the phone's angle of the picture on show, and of the one being started.
    shown: Cell<(bool, u16)>,
    next: Cell<(bool, u16)>,
    ended: RefCell<Option<String>>,
    take: RefCell<Option<Take>>,
    /// A file is being opened or finished.
    busy: Cell<bool>,
    /// Record from the first picture on.
    record_on: Cell<bool>,
    /// The phone's microphone is open, or to be opened, for a recording; and whether it was asked for at the last
    /// start.
    mic: Cell<bool>,
    mic_launched: Cell<bool>,
    finishing: RefCell<std::sync::Weak<Recorder>>,
}

impl ShapedCamera {
    pub fn new(around: Weak<dyn Around>, session: Rc<Session>) -> Rc<ShapedCamera> {
        let c = Rc::new_cyclic(|me| ShapedCamera {
            me: me.clone(),
            around,
            session,
            on: Cell::new(false),
            begun: Cell::new(false),
            seen: Cell::new(false),
            light_due: Cell::new(false),
            gen: Cell::new(0),
            launched: RefCell::default(),
            shown: Cell::new((false, 0)),
            next: Cell::new((false, 0)),
            ended: RefCell::default(),
            take: RefCell::default(),
            busy: Cell::new(false),
            record_on: Cell::new(false),
            mic: Cell::new(false),
            mic_launched: Cell::new(false),
            finishing: RefCell::default(),
        });
        let weak = Rc::downgrade(&c);
        c.session.connect_changed(move || {
            if let Some(c) = weak.upgrade() {
                c.watch();
            }
        });
        c
    }

    // ---- Reading ------------------------------------------------------------------------------------

    pub fn is_on(&self) -> bool {
        self.on.get()
    }

    pub fn session(&self) -> &Rc<Session> {
        &self.session
    }

    pub fn phase(&self) -> TunnelPhase {
        if !self.on.get() {
            return TunnelPhase::Off;
        }
        if !self.begun.get() {
            return TunnelPhase::Starting;
        }
        match self.session.state() {
            State::Live => TunnelPhase::Live,
            // The last picture is up.
            State::Reconnecting(Cause::Restart) => TunnelPhase::Live,
            State::Reconnecting(Cause::Lost) => TunnelPhase::Lost,
            State::Idle | State::Starting => TunnelPhase::Starting,
            State::Ended(_) => TunnelPhase::Off,
        }
    }

    pub fn ended(&self) -> Option<String> {
        self.ended.borrow().clone()
    }

    pub fn picture(&self) -> Option<gdk::Paintable> {
        self.session.format().and_then(|_| self.session.paintable())
    }

    /// The clockwise turn that keeps the picture upright. A locked angle is the phone's to draw.
    pub fn turn(&self) -> u16 {
        let auto = self.launched.borrow().as_ref().is_some_and(|w| w.orientation.is_none());
        let (front, launch) = self.shown.get();
        match self.around.upgrade() {
            Some(a) if auto && self.on.get() => upright_turn(front, launch, a.held()),
            _ => 0,
        }
    }

    /// The picture as it is shown, turn and all.
    pub fn snapshot(&self) -> Option<gdk::Texture> {
        self.session.snapshot().map(|t| turned(&t, self.turn()))
    }

    /// The angle that locks the picture a quarter further than it is now.
    pub fn quarter_further(&self) -> u16 {
        let now = match (&*self.launched.borrow(), self.around.upgrade()) {
            (Some(Wish { orientation: Some(to), .. }), _) => *to,
            (Some(w), Some(a)) => capture_angle(w.front(), a.sensors(), a.held()),
            _ => 0,
        };
        (now + 90) % 360
    }

    // ---- Starting and stopping ------------------------------------------------------------------------

    /// Starts in `delay`: the phone lends its camera to one program at a time.
    pub fn start(&self, delay: Duration) {
        if self.on.replace(true) {
            return;
        }
        self.begun.set(false);
        self.seen.set(false);
        self.record_on.set(false);
        self.mic.set(false);
        self.launched.take();
        self.ended.take();
        let gen = self.next_gen();
        let (me, around) = (self.me.clone(), self.around.clone());
        glib::spawn_future_local(async move {
            glib::timeout_future(delay).await;
            let Some(a) = around.upgrade() else { return };
            let auto = a.wish().orientation.is_none();
            a.prepare(auto).await;
            let Some(c) = me.upgrade().filter(|c| c.on.get() && c.gen.get() == gen) else { return };
            let options = c.options(&*a);
            c.shown.set(c.next.get());
            c.begun.set(true);
            c.session.start(options);
        });
        self.changed();
    }

    /// The future resolves once the phone's camera is free again.
    pub fn stop(&self) -> impl Future<Output = ()> + 'static {
        self.next_gen();
        self.record_on.set(false);
        self.stop_take();
        self.on.set(false);
        let done = self.session.stop();
        self.changed();
        done
    }

    fn next_gen(&self) -> u64 {
        self.gen.set(self.gen.get() + 1);
        self.gen.get()
    }

    /// The options for a start now, with the picture upright.
    fn options(&self, a: &dyn Around) -> SessionOptions {
        let wish = a.wish();
        let held = a.at_launch();
        let mut o = wish.options.clone();
        o.capture_orientation = wish.orientation.unwrap_or_else(|| capture_angle(wish.front(), a.sensors(), held));
        o.audio_enabled = self.mic.get();
        self.mic_launched.set(o.audio_enabled);
        self.next.set((wish.front(), held));
        *self.launched.borrow_mut() = Some(wish);
        SessionOptions::camera(&o)
    }

    /// The saved settings changed. A recording keeps the picture it began with.
    pub fn follow(&self) {
        let Some(a) = self.around.upgrade().filter(|_| self.on.get() && self.begun.get()) else { return };
        if self.is_recording() || self.busy.get() {
            return;
        }
        let wish = a.wish();
        let same = {
            let mut l = self.launched.borrow_mut();
            let Some(l) = l.as_mut() else { return };
            let same = l.same_picture(&wish) && self.mic.get() == self.mic_launched.get();
            if same && std::mem::replace(&mut l.options.torch, wish.options.torch) != wish.options.torch {
                self.light_due.set(!self.session.camera_torch(wish.options.torch));
            }
            same
        };
        let gen = self.next_gen();
        if same {
            return;
        }
        let me = self.me.clone();
        after(REST, move || {
            if let Some(c) = me.upgrade().filter(|c| c.on.get() && c.gen.get() == gen && !c.is_recording()) {
                c.start_again();
            }
        });
    }

    fn start_again(&self) {
        if let Some(a) = self.around.upgrade() {
            let options = self.options(&*a);
            self.session.change(|o| *o = options);
        }
    }

    fn watch(&self) {
        if !self.on.get() || !self.begun.get() {
            return self.changed();
        }
        match self.session.state() {
            State::Live => {
                self.seen.set(true);
                self.shown.set(self.next.get());
                let light = self.launched.borrow().as_ref().map(|w| w.options.torch);
                if let (true, Some(on)) = (self.light_due.replace(false), light) {
                    self.session.camera_torch(on);
                }
                if self.record_on.replace(false) {
                    self.start_take();
                }
            }
            State::Ended(why) => {
                let waited = self.record_on.replace(false);
                self.stop_take();
                self.on.set(false);
                match (why, self.around.upgrade()) {
                    (Ended::Stopped | Ended::PhoneChanged, _) => {}
                    (why, Some(a)) if !self.seen.get() => a.refused(why.message()),
                    (why, _) => *self.ended.borrow_mut() = Some(why.message()),
                }
                if waited {
                    self.took();
                }
            }
            _ => {}
        }
        self.changed();
    }

    fn changed(&self) {
        if let Some(a) = self.around.upgrade() {
            a.changed();
        }
    }

    /// The microphone is closed as soon as nothing is recorded.
    fn took(&self) {
        self.mic.set(false);
        if let Some(a) = self.around.upgrade() {
            a.took();
        }
    }

    // ---- Recording ------------------------------------------------------------------------------------

    pub fn is_recording(&self) -> bool {
        self.take.borrow().is_some()
    }

    /// A recording is being started or finished.
    pub fn recording_busy(&self) -> bool {
        self.busy.get() || self.record_on.get()
    }

    pub fn recording(&self) -> Option<Recording> {
        let t = self.take.borrow();
        let t = t.as_ref()?;
        let bytes = std::fs::metadata(&t.path).map(|m| m.len()).unwrap_or(0);
        Some(Recording { seconds: t.started.elapsed().as_secs_f64(), bytes })
    }

    pub fn toggle_recording(&self) {
        if self.is_recording() {
            self.stop_take();
            self.changed();
        } else {
            self.record_when_live();
        }
    }

    pub fn record_when_live(&self) {
        if !self.on.get() || self.is_recording() || self.busy.get() {
            return;
        }
        self.mic.set(self.around.upgrade().is_some_and(|a| a.microphone()));
        let begun = self.begun.get();
        if begun && self.mic.get() != self.mic_launched.get() {
            // The picture comes back with the sound; then `watch` begins the file.
            self.record_on.set(true);
            self.next_gen();
            self.start_again();
        } else if begun && self.session.state() == State::Live {
            self.start_take();
        } else {
            self.record_on.set(true);
        }
        self.changed();
    }

    /// Writes the stream as it comes into a new file.
    fn start_take(&self) {
        let (Some(_), Some(a)) = (self.session.recording_format(), self.around.upgrade()) else { return };
        if self.take.borrow().is_some() || self.busy.replace(true) {
            return;
        }
        let (dir, format) = a.recording_place();
        let (me, session, mic) = (self.me.clone(), Rc::clone(&self.session), self.mic.get());
        glib::spawn_future_local(async move {
            let Some((codec, sound)) = session.recording_format_with_sound().await else {
                if let Some(c) = me.upgrade() {
                    c.busy.set(false);
                    a.notice("The recording did not start: the camera's picture was interrupted.");
                    c.took();
                    // Without the microphone again.
                    c.follow();
                    c.changed();
                }
                return;
            };
            let opened = gio::spawn_blocking(move || {
                let path = pick_named(&dir, format, true)?;
                let r = Recorder::start(&path, Spec { format, codec, sound })?;
                r.expect_two_clocks();
                Ok::<_, String>((path, r))
            })
            .await
            .unwrap_or_else(|_| Err("The recording could not start.".into()));
            let Some(c) = me.upgrade() else { return };
            c.busy.set(false);
            match opened {
                Ok((path, r)) => {
                    let recorder = Arc::new(r);
                    let take = Take { path, format, started: Instant::now(), recorder: Arc::clone(&recorder) };
                    *c.take.borrow_mut() = Some(take);
                    if c.on.get() && c.session.state().is_active() {
                        c.session.set_recorder(Some(recorder));
                        c.tick();
                        if mic && sound.is_none() {
                            a.notice("Recording without sound: the phone did not give its microphone.");
                        }
                    } else {
                        c.stop_take();
                    }
                }
                Err(why) => {
                    a.notice(&why);
                    c.took();
                    c.follow();
                }
            }
            c.changed();
        });
    }

    /// The length on the button moves on.
    fn tick(&self) {
        let me = self.me.clone();
        glib::spawn_future_local(async move {
            loop {
                glib::timeout_future(TICK).await;
                match me.upgrade().filter(|c| c.is_recording()) {
                    Some(c) => c.changed(),
                    None => break,
                }
            }
        });
    }

    /// Finishes the file and says where it is.
    fn stop_take(&self) {
        let Some(t) = self.take.borrow_mut().take() else { return };
        self.finishing.replace(Arc::downgrade(&t.recorder));
        self.session.set_recorder(None);
        self.busy.set(true);
        let (me, around) = (self.me.clone(), self.around.clone());
        glib::spawn_future_local(async move {
            let path = t.path.clone();
            let watched = t.started.elapsed().as_secs_f64();
            let done = gio::spawn_blocking(move || {
                t.recorder.finish();
                let check = check_file(&t.path, t.format);
                if check == RecordingCheck::Empty {
                    let _ = std::fs::remove_file(&t.path);
                }
                (check, LastTake::of(&t.path, check, watched))
            })
            .await;
            let (check, last) = done.unwrap_or((RecordingCheck::Missing, None));
            if let Some(a) = around.upgrade() {
                if let Some(last) = last {
                    a.keep_last(last);
                }
                a.notice(&saved_line(&path, check));
            }
            if let Some(c) = me.upgrade() {
                c.busy.set(false);
                c.took();
                // What was changed meanwhile, and the microphone.
                c.follow();
                c.changed();
            }
        });
    }

    /// What still records or is being written, for the app's last moments ([`Recorder::finish`]).
    pub fn recording_for_quit(&self) -> Option<Arc<Recorder>> {
        let running = self.take.borrow_mut().take().map(|t| t.recorder);
        if running.is_some() {
            self.session.set_recorder(None);
        }
        running.or_else(|| self.finishing.borrow().upgrade())
    }
}

/// `t` turned clockwise by a multiple of 90 degrees.
fn turned(t: &gdk::Texture, degrees: u16) -> gdk::Texture {
    let side = |v: i32| usize::try_from(v).unwrap_or(0);
    let (w, h) = (side(t.width()), side(t.height()));
    if degrees == 0 || w == 0 || h == 0 {
        return t.clone();
    }
    let mut dl = gdk::TextureDownloader::new(t);
    dl.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = dl.download_bytes();
    let (out, nw, nh) = turn_pixels(&bytes, w, h, stride, degrees);
    let size = |v: usize| i32::try_from(v).unwrap_or(0);
    let bytes = glib::Bytes::from_owned(out);
    gdk::MemoryTexture::new(size(nw), size(nh), gdk::MemoryFormat::R8g8b8a8, &bytes, nw * 4).upcast()
}

/// (pixels, width, height), four bytes a pixel and no gap between rows.
fn turn_pixels(src: &[u8], w: usize, h: usize, stride: usize, degrees: u16) -> (Vec<u8>, usize, usize) {
    let (nw, nh) = if degrees % 180 == 90 { (h, w) } else { (w, h) };
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match degrees {
                90 => (y, h - 1 - x),
                180 => (w - 1 - x, h - 1 - y),
                270 => (w - 1 - y, x),
                _ => (x, y),
            };
            let at = sy * stride + sx * 4;
            out.extend_from_slice(src.get(at..at + 4).unwrap_or(&[0; 4]));
        }
    }
    (out, nw, nh)
}

#[cfg(test)]
#[path = "shaped_camera_tests.rs"]
mod tests;
