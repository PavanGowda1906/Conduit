//! The current track's picture for the whole app (the Mac's `NowPlayingArtStore`): decoded once off the main thread,
//! kept in memory only, never logged. While the theme follows Now Playing and something plays, its colours are the
//! theme's and lie behind every window, and both change together.

use super::art::Art;
use super::{fingerprint, Track};
use crate::design::picture;
use crate::features::Observers;
use crate::state::{Changes, StateData};
use crate::theme::store::DynamicSource;
use crate::ui::Ctx;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// The old picture stays this long under a new title: the new one takes a moment to arrive.
const PATIENCE: Duration = Duration::from_millis(1_500);
/// Between two songs, and while one loads, the phone reports a pause: the colours stay this long.
const PAUSE_GRACE: Duration = Duration::from_millis(if cfg!(test) { 600 } else { 5_000 });

pub struct ArtStore {
    ctx: Ctx,
    art: RefCell<Option<Art>>,
    /// Of the picture that shows or is being decoded; 0 without one.
    key: Cell<u64>,
    /// Of the picture behind the windows; 0 without one.
    ambient: Cell<u64>,
    wait: Cell<Option<glib::SourceId>>,
    /// Running while the colours wait out a pause.
    leaving: Cell<Option<glib::SourceId>>,
    /// The track `wait` waits for.
    awaited: RefCell<Option<Track>>,
    observers: Observers,
}

impl ArtStore {
    pub fn start(ctx: &Ctx) -> Rc<ArtStore> {
        let s = Rc::new(ArtStore {
            ctx: ctx.clone(),
            art: RefCell::default(),
            key: Cell::new(0),
            ambient: Cell::new(0),
            wait: Cell::default(),
            leaving: Cell::default(),
            awaited: RefCell::default(),
            observers: Observers::default(),
        });
        let weak = Rc::downgrade(&s);
        ctx.state.listen(move |d, changes| {
            if let Some(s) = weak.upgrade().filter(|_| changes.contains(Changes::TELEMETRY | Changes::SESSION | Changes::SETTINGS)) {
                s.update(d);
            }
        });
        s
    }

    pub fn art(&self) -> Option<Art> {
        self.art.borrow().clone()
    }

    /// Runs `f` whenever the picture changes.
    pub fn connect(&self, f: impl Fn() + 'static) {
        self.observers.add(f);
    }

    fn update(self: &Rc<Self>, d: &StateData) {
        if crate::design::demo::enabled() {
            return;
        }
        let media = d.telemetry.as_ref().filter(|_| d.is_active()).map(|t| &t.media);
        let track = media.and_then(Track::new);
        let jpeg = media.filter(|_| track.is_some()).and_then(|m| m.artwork_jpeg.as_ref()).filter(|j| !j.is_empty());
        match (&track, jpeg) {
            (None, _) => self.clear(),
            (Some(_), Some(jpeg)) => {
                self.stop_waiting();
                let key = fingerprint(jpeg);
                if self.key.replace(key) != key {
                    log::debug!("artwork: {} bytes", jpeg.len());
                    let jpeg = jpeg.clone();
                    let weak = Rc::downgrade(self);
                    self.ctx.hub.spawn_blocking(
                        move || Art::decode(jpeg),
                        move |art| {
                            // Another picture may have come meanwhile.
                            if let Some(s) = weak.upgrade().filter(|s| s.key.get() == key) {
                                s.set(art);
                            }
                        },
                    );
                }
            }
            (Some(t), None) => {
                // Every track gets the full time; a play or pause in between does not extend it.
                let same = self.awaited.borrow().as_ref().is_some_and(|a| a.is_same_as(t));
                if self.key.get() != 0 && !same {
                    self.stop_waiting();
                    self.awaited.replace(Some(t.clone()));
                    let weak = Rc::downgrade(self);
                    self.wait.set(Some(glib::timeout_add_local_once(PATIENCE, move || {
                        if let Some(s) = weak.upgrade() {
                            s.wait.set(None);
                            s.clear();
                        }
                    })));
                }
            }
        }
        self.publish(track.is_some_and(|t| t.playing));
    }

    /// Sizes and yes or no only.
    fn set(self: &Rc<Self>, art: Option<Art>) {
        log::debug!("artwork: decoded {}, a colour {}", art.is_some(), art.as_ref().is_some_and(|a| a.seed.is_some()));
        self.art.replace(art);
        self.publish(self.is_playing());
        self.observers.notify();
    }

    fn is_playing(&self) -> bool {
        self.ctx.state.with(|d| d.is_active() && d.telemetry.as_ref().is_some_and(|t| t.media.is_playing))
    }

    fn stop_waiting(&self) {
        self.awaited.replace(None);
        if let Some(id) = self.wait.take() {
            id.remove();
        }
    }

    fn clear(self: &Rc<Self>) {
        self.stop_waiting();
        self.key.set(0);
        if self.art.take().is_some() {
            self.observers.notify();
        }
        self.publish(false);
    }

    /// The picture behind the windows and, with it, the theme's colours. When only the music stopped, they wait for
    /// it instead of leaving at once.
    fn publish(self: &Rc<Self>, playing: bool) {
        let Some(theme) = crate::theme::store() else { return };
        let follows = theme.dynamic_source() == DynamicSource::NowPlaying;
        let waits = !playing && follows && self.ambient.get() != 0 && self.art.borrow().is_some();
        let leaving = self.leaving.take();
        if waits {
            let weak = Rc::downgrade(self);
            self.leaving.set(Some(leaving.unwrap_or_else(|| {
                glib::timeout_add_local_once(PAUSE_GRACE, move || {
                    if let Some(s) = weak.upgrade() {
                        s.leaving.set(None);
                        s.show_behind(false);
                    }
                })
            })));
            return;
        }
        if let Some(id) = leaving {
            id.remove();
        }
        self.show_behind(playing);
    }

    fn show_behind(&self, playing: bool) {
        let Some(theme) = crate::theme::store() else { return };
        let art = self.art.borrow();
        let art = art.as_ref().filter(|_| playing && theme.dynamic_source() == DynamicSource::NowPlaying);
        let id = art.map_or(0, |a| a.id);
        if self.ambient.replace(id) == id {
            return;
        }
        let (colours, seed) = (art.map(|a| a.ambient.clone()), art.and_then(|a| a.seed));
        // Before the theme: its cards become see-through with the new colours at once.
        picture::show(colours);
        theme.set_artwork_seed(seed);
    }

    /// Demo mode's picture.
    pub fn show_sample(self: &Rc<Self>, art: Art) {
        self.art.replace(Some(art));
        self.publish(true);
        self.observers.notify();
    }
}
