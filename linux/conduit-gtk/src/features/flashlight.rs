//! The phone's flashlight without a camera (`PhoneFlashlightController.swift`, `PhoneTorchRoute` and
//! `FlashlightRestore` on the Mac). The Mirror page's Torch tile uses it while no camera runs; a running
//! camera has its own light. The phone switches a flashlight it lit for this computer off again when the
//! session ends.

use crate::client::HubEvent;
use crate::scrcpy_ui::{prefs, Scrcpy};
use crate::state::{Changes, StateData};
use crate::ui::Ctx;
use conduit_ffi::{ConduitError, PhoneTorchState, WirelessStreamKind};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const NOT_CONNECTED: &str = "Connect your phone to use the flashlight";
const NO_FLASH: &str = "This phone has no flash";

/// Which light the Torch tile switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorchRoute {
    /// The camera in this window holds the lens: its own light.
    AppCamera,
    /// scrcpy's camera holds the lens: it starts again with `--camera-torch`.
    ScrcpyCamera,
    /// No camera runs: the phone's flashlight.
    Flashlight,
    Unavailable,
}

impl TorchRoute {
    pub fn choose(app_camera: bool, scrcpy_camera: bool, tunnel_active: bool) -> TorchRoute {
        match (app_camera, scrcpy_camera, tunnel_active) {
            (true, ..) => TorchRoute::AppCamera,
            (_, true, _) => TorchRoute::ScrcpyCamera,
            (.., true) => TorchRoute::Flashlight,
            _ => TorchRoute::Unavailable,
        }
    }
}

/// Keeps a lit flashlight lit across a short disconnect (cable pulled, Wi-Fi blip): the phone switches it
/// off with the session, so it is lit again only when the phone is back within [`FlashlightRestore::WINDOW`].
#[derive(Debug, Default)]
struct FlashlightRestore {
    until: Option<Instant>,
}

impl FlashlightRestore {
    const WINDOW: Duration = Duration::from_secs(20);

    fn disconnected(&mut self, was_on: bool, now: Instant) {
        self.until = was_on.then(|| now + Self::WINDOW);
    }

    /// The phone is back: true, once, when the light should go on again.
    fn reconnected(&mut self, now: Instant) -> bool {
        self.until.take().is_some_and(|until| now < until)
    }

    /// The user switched it, or a camera took the lens.
    fn cancel(&mut self) {
        self.until = None;
    }
}

/// What to ask of the phone: switch the light, or (`None`) tell how it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ask {
    turn: Option<bool>,
    generation: u64,
}

/// The flashlight as far as this computer knows. Every change that needs the phone returns the question.
#[derive(Debug, Default)]
struct Light {
    on: bool,
    /// `None` until the phone has answered once.
    available: Option<bool>,
    busy: bool,
    /// Why the last request failed, in the tile's words.
    problem: Option<String>,
    connected: bool,
    camera: bool,
    /// Only the newest request may change what is shown.
    generation: u64,
    restore: FlashlightRestore,
}

impl Light {
    fn ask(&mut self, turn: Option<bool>) -> Option<Ask> {
        if !self.connected {
            return None;
        }
        self.generation += 1;
        if turn.is_some() {
            self.busy = true;
            self.problem = None;
        }
        Some(Ask { turn, generation: self.generation })
    }

    fn set(&mut self, on: bool) -> Option<Ask> {
        if !on {
            self.restore.cancel();
        }
        if !self.connected {
            self.problem = Some(NOT_CONNECTED.into());
        }
        self.ask(Some(on))
    }

    fn connection_changed(&mut self, active: bool, now: Instant) -> Option<Ask> {
        if active == self.connected {
            return None;
        }
        self.connected = active;
        self.generation += 1;
        self.busy = false;
        if active {
            let again = self.restore.reconnected(now) && !self.camera;
            return self.ask(again.then_some(true));
        }
        // The phone switches it off when the session ends.
        self.restore.disconnected(self.on, now);
        self.on = false;
        self.problem = None;
        None
    }

    /// Another session took over without a break. The phone put the light out with the old one.
    fn session_replaced(&mut self) -> Option<Ask> {
        let again = self.on && !self.camera;
        self.ask(again.then_some(true))
    }

    /// Opening the lens puts the flashlight out; once the lens is free the real state is read back.
    fn camera_running_changed(&mut self, running: bool) -> Option<Ask> {
        if running == self.camera {
            return None;
        }
        self.camera = running;
        if !running {
            return self.ask(None);
        }
        self.restore.cancel();
        self.generation += 1;
        self.on = false;
        self.busy = false;
        None
    }

    fn answered(&mut self, generation: u64, r: Result<PhoneTorchState, ConduitError>) {
        if generation != self.generation {
            return;
        }
        self.busy = false;
        match r {
            Ok(s) => {
                self.available = Some(s.available);
                self.on = s.on;
                self.problem = (!s.available).then(|| NO_FLASH.into());
            }
            Err(e) => {
                if matches!(e, ConduitError::Remote { status: 503 }) {
                    self.available = Some(false);
                }
                self.problem = Some(message(&e));
            }
        }
    }
}

fn message(e: &ConduitError) -> String {
    match e {
        ConduitError::NotConnected => NOT_CONNECTED.into(),
        ConduitError::Timeout => "The phone did not answer".into(),
        ConduitError::Remote { status } => match status {
            404 => "Update the Conduit phone app to use the flashlight".into(),
            409 => "Another app on the phone is using the camera".into(),
            403 => "The camera is disabled on the phone".into(),
            503 => NO_FLASH.into(),
            _ => format!("Flashlight unavailable (phone error {status})"),
        },
        _ => "Flashlight unavailable".into(),
    }
}

/// The running camera, as far as its light goes.
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraLight {
    pub front: bool,
    pub on: bool,
    pub has_flash: bool,
    pub recording: bool,
}

/// What the Torch tile shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorchTile {
    pub route: TorchRoute,
    pub on: bool,
    pub can: bool,
    pub words: String,
}

impl TorchTile {
    fn new(route: TorchRoute, c: CameraLight, l: &Light) -> TorchTile {
        let (on, can, words) = match route {
            TorchRoute::AppCamera | TorchRoute::ScrcpyCamera => {
                let has_flash = c.has_flash || route == TorchRoute::ScrcpyCamera;
                let on = c.on && !c.front && has_flash;
                let words = match () {
                    _ if c.front => "Available on the back camera only",
                    _ if !has_flash => "No flash on this lens",
                    _ if c.recording => "Locked while recording",
                    _ if on => "Camera light on",
                    _ if route == TorchRoute::ScrcpyCamera => "Tap to light the camera (restarts the preview)",
                    _ => "Tap to light the camera",
                };
                (on, !c.front && has_flash && !c.recording, words.to_owned())
            }
            TorchRoute::Flashlight => {
                let words = match &l.problem {
                    _ if l.busy => "Switching…".into(),
                    Some(p) => p.clone(),
                    None if l.on => "Phone flashlight on".into(),
                    None => "Tap to switch on the phone's flashlight".into(),
                };
                (l.on, l.available != Some(false) && !l.busy, words)
            }
            TorchRoute::Unavailable => (false, false, NOT_CONNECTED.into()),
        };
        TorchTile { route, on, can, words }
    }

    pub fn help(&self) -> &'static str {
        if self.route == TorchRoute::Flashlight {
            "Switch the phone's flashlight on or off"
        } else {
            "Switch the camera light on or off"
        }
    }
}

pub struct Flashlight {
    ctx: Ctx,
    light: RefCell<Light>,
    epoch: Cell<u64>,
}

impl Flashlight {
    pub fn start(ctx: &Ctx) -> Rc<Flashlight> {
        let f = Rc::new(Flashlight { ctx: ctx.clone(), light: RefCell::default(), epoch: Cell::new(0) });
        let weak = Rc::downgrade(&f);
        ctx.hub.subscribe(move |ev| {
            // Another phone's light is not this one's.
            if let (HubEvent::PhoneChanged, Some(f)) = (ev, weak.upgrade()) {
                let mut l = f.light.borrow_mut();
                let (generation, camera, connected) = (l.generation + 1, l.camera, l.connected);
                *l = Light { generation, camera, connected, ..Light::default() };
            }
        });
        let weak = Rc::downgrade(&f);
        ctx.state.listen(move |d: &StateData, ch: Changes| {
            if let Some(f) = weak.upgrade().filter(|_| ch.contains(Changes::SESSION)) {
                f.session_changed(d.is_active(), d.session.epoch);
            }
        });
        f
    }

    fn session_changed(self: &Rc<Self>, active: bool, epoch: u64) {
        let other = self.epoch.replace(epoch) != epoch;
        let ask = {
            let mut l = self.light.borrow_mut();
            if active && l.connected && other {
                l.session_replaced()
            } else {
                l.connection_changed(active, Instant::now())
            }
        };
        self.send(ask);
    }

    pub fn toggle(self: &Rc<Self>) {
        let ask = {
            let mut l = self.light.borrow_mut();
            let on = !l.on;
            l.set(on)
        };
        self.send(ask);
    }

    /// The camera starts: a lit flashlight stays lit as the camera's light, and an unlit one starts it dark.
    pub fn hand_to_camera(&self) {
        let on = {
            let l = self.light.borrow();
            if l.camera {
                return;
            }
            l.on
        };
        let mut view = prefs::camera_view(&self.ctx.settings.borrow().extra);
        if view.torch != on {
            view.torch = on;
            self.ctx.update_settings(move |s| prefs::write_camera_view(&mut s.extra, &view));
        }
    }

    pub fn tile(&self, scrcpy_camera: bool, camera: CameraLight) -> TorchTile {
        let tunnel = self.ctx.state.with(StateData::is_active) || crate::design::demo::enabled();
        TorchTile::new(TorchRoute::choose(app_camera(), scrcpy_camera, tunnel), camera, &self.light.borrow())
    }

    fn send(self: &Rc<Self>, ask: Option<Ask>) {
        changed();
        // The sample phone answers nothing.
        let Some(Ask { turn, generation }) = ask.filter(|_| !crate::design::demo::enabled()) else { return };
        let weak = Rc::downgrade(self);
        self.ctx.hub.call(
            move |c| async move {
                match turn {
                    Some(on) => c.set_phone_torch(on).await,
                    None => c.get_phone_torch().await,
                }
            },
            move |r| {
                if let Some(f) = weak.upgrade() {
                    f.light.borrow_mut().answered(generation, r);
                    changed();
                }
            },
        );
    }
}

/// Tells the flashlight whenever a camera, in this window or scrcpy's, starts or stops.
pub fn follow_camera(scrcpy: &Rc<Scrcpy>) {
    let weak = Rc::downgrade(scrcpy);
    scrcpy.changed.add(move || {
        if let (Some(s), Some(f)) = (weak.upgrade(), super::existing()) {
            let on = s.camera.is_running() || s.camera.is_busy() || app_camera();
            let ask = f.flashlight.light.borrow_mut().camera_running_changed(on);
            if ask.is_some() {
                f.flashlight.send(ask);
            }
        }
    });
}

fn app_camera() -> bool {
    crate::mirror::shaped_camera_on()
        || crate::wireless_video::existing().is_some_and(|v| v.is_active(WirelessStreamKind::Camera))
}

/// The page looks again. Later: the caller may be one of its listeners.
fn changed() {
    glib::idle_add_local_once(|| {
        if let Some(s) = crate::scrcpy_ui::existing() {
            s.changed.emit();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIT: PhoneTorchState = PhoneTorchState { available: true, on: true };
    const DARK: PhoneTorchState = PhoneTorchState { available: true, on: false };

    fn connected(lit: bool) -> (Light, Instant) {
        let (mut l, now) = (Light::default(), Instant::now());
        let ask = l.connection_changed(true, now).expect("reads the state");
        assert_eq!(ask.turn, None);
        l.answered(ask.generation, Ok(if lit { LIT } else { DARK }));
        assert_eq!(l.on, lit);
        (l, now)
    }

    #[test]
    fn torch_route_follows_who_holds_the_camera() {
        assert_eq!(TorchRoute::choose(true, false, true), TorchRoute::AppCamera);
        assert_eq!(TorchRoute::choose(false, true, false), TorchRoute::ScrcpyCamera);
        assert_eq!(TorchRoute::choose(false, false, true), TorchRoute::Flashlight);
        assert_eq!(TorchRoute::choose(false, false, false), TorchRoute::Unavailable);
    }

    #[test]
    fn relights_only_after_a_brief_drop_of_a_lit_light() {
        let t0 = Instant::now();
        let s = Duration::from_secs;
        let mut r = FlashlightRestore::default();
        r.disconnected(true, t0);
        assert!(r.reconnected(t0 + s(1)));
        assert!(!r.reconnected(t0 + s(2)), "one-shot");
        r.disconnected(true, t0);
        assert!(!r.reconnected(t0 + FlashlightRestore::WINDOW + s(1)), "gone too long");
        r.disconnected(false, t0);
        assert!(!r.reconnected(t0 + s(1)), "was off");
        r.disconnected(true, t0);
        r.cancel();
        assert!(!r.reconnected(t0 + s(1)), "cancelled");
    }

    #[test]
    fn a_dropped_link_puts_the_light_back_on() {
        let (mut l, now) = connected(true);
        assert_eq!(l.connection_changed(false, now), None);
        assert!(!l.on);
        assert_eq!(l.connection_changed(true, now).and_then(|a| a.turn), Some(true));
        assert!(l.busy);
        // The same without a break between the sessions.
        let (mut l, _) = connected(true);
        assert_eq!(l.session_replaced().and_then(|a| a.turn), Some(true));
        let (mut l, _) = connected(false);
        assert_eq!(l.session_replaced().map(|a| a.turn), Some(None));
    }

    #[test]
    fn a_camera_takes_the_light_over() {
        let (mut l, now) = connected(true);
        assert_eq!(l.camera_running_changed(true), None);
        assert!(!l.on);
        // Not lit behind the camera's back.
        l.connection_changed(false, now);
        assert_eq!(l.connection_changed(true, now).map(|a| a.turn), Some(None));
        assert_eq!(l.camera_running_changed(false).map(|a| a.turn), Some(None), "read back once the lens is free");
        assert_eq!(l.camera_running_changed(false), None);
    }

    #[test]
    fn only_the_newest_answer_counts() {
        let (mut l, _) = connected(false);
        let first = l.set(true).expect("asked").generation;
        let second = l.set(false).expect("asked").generation;
        l.answered(first, Ok(LIT));
        assert!(!l.on && l.busy);
        l.answered(second, Ok(DARK));
        assert!(!l.on && !l.busy);
    }

    #[test]
    fn a_refusal_says_why() {
        let words = |status| {
            let (mut l, _) = connected(false);
            let g = l.set(true).expect("asked").generation;
            l.answered(g, Err(ConduitError::Remote { status }));
            (l.problem.unwrap_or_default(), l.available)
        };
        assert_eq!(words(404).0, "Update the Conduit phone app to use the flashlight");
        assert_eq!(words(409).0, "Another app on the phone is using the camera");
        assert_eq!(words(403).0, "The camera is disabled on the phone");
        assert_eq!(words(503), (NO_FLASH.into(), Some(false)));
        assert_eq!(words(500).0, "Flashlight unavailable (phone error 500)");
        assert_eq!(message(&ConduitError::Timeout), "The phone did not answer");
        assert_eq!(message(&ConduitError::Conflict), "Flashlight unavailable");
        let mut l = Light::default();
        assert_eq!(l.set(true), None);
        assert_eq!(l.problem.as_deref(), Some(NOT_CONNECTED));
    }

    #[test]
    fn the_tile_says_what_a_tap_does() {
        let (mut l, _) = connected(false);
        let tile = |route, c, l: &Light| {
            let t = TorchTile::new(route, c, l);
            (t.on, t.can, t.words)
        };
        let back = CameraLight { has_flash: true, ..CameraLight::default() };
        let is = |on, can, words: &str| (on, can, words.to_owned());
        use TorchRoute::*;
        assert_eq!(tile(Flashlight, back, &l), is(false, true, "Tap to switch on the phone's flashlight"));
        let g = l.set(true).expect("asked").generation;
        assert_eq!(tile(Flashlight, back, &l), is(false, false, "Switching…"));
        l.answered(g, Ok(LIT));
        assert_eq!(tile(Flashlight, back, &l), is(true, true, "Phone flashlight on"));
        assert_eq!(tile(Unavailable, back, &l), is(false, false, NOT_CONNECTED));
        assert_eq!(tile(AppCamera, back, &l), is(false, true, "Tap to light the camera"));
        assert_eq!(tile(AppCamera, CameraLight::default(), &l), is(false, false, "No flash on this lens"));
        assert_eq!(tile(ScrcpyCamera, back, &l), is(false, true, "Tap to light the camera (restarts the preview)"));
        let lit = CameraLight { on: true, ..back };
        assert_eq!(tile(ScrcpyCamera, lit, &l), is(true, true, "Camera light on"));
        assert_eq!(tile(ScrcpyCamera, CameraLight { recording: true, ..lit }, &l), is(true, false, "Locked while recording"));
        assert_eq!(tile(AppCamera, CameraLight { front: true, ..lit }, &l), is(false, false, "Available on the back camera only"));
        // A phone without a flash.
        let g = l.set(true).expect("asked").generation;
        l.answered(g, Ok(PhoneTorchState { available: false, on: false }));
        assert_eq!(tile(Flashlight, back, &l), is(false, false, NO_FLASH));
    }
}
