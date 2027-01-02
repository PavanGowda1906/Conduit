//! How the phone is held while the camera runs with its orientation on Auto (`CameraController.swift` and
//! `CameraDisplayRotation.swift` on the Mac): the "Physical: N°" beside the chips, and which way up the shaped
//! camera's picture is. The phone reads its own motion sensor, so this works with Auto-Rotate off.

use crate::client::HubEvent;
use crate::ui::Ctx;
use async_channel::{Receiver, Sender};
use conduit_ffi::{CameraOrientationListener, CameraOrientationSubscription, CameraOrientationUpdate, CameraSensors};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

/// How the lenses of most phones are built in (back, front).
const USUAL_SENSORS: (u16, u16) = (90, 270);
/// The picture turns once the phone is held still.
const SETTLE: Duration = Duration::from_millis(500);
/// A camera that starts waits this long for the phone's answers.
const PATIENCE: Duration = Duration::from_secs(2);

/// The nearest of 0, 90, 180 and 270.
pub fn quadrant(degrees: u16) -> u16 {
    ((degrees % 360 + 45) / 90 % 4) * 90
}

/// The clockwise turn that keeps a picture upright which was upright when the phone was held at `launch`.
/// Back lenses follow the phone, front lenses mirror it.
pub fn upright_turn(front: bool, launch: u16, now: u16) -> u16 {
    let turned = (quadrant(now) + 360 - quadrant(launch)) % 360;
    if front {
        (360 - turned) % 360
    } else {
        turned
    }
}

/// The turn scrcpy's server is asked for, so the picture is upright now. `sensors`: back and front.
pub fn capture_angle(front: bool, sensors: Option<(u16, u16)>, physical: u16) -> u16 {
    let (back, selfie) = sensors.unwrap_or(USUAL_SENSORS);
    let sensor = if front { selfie } else { back };
    conduit_ffi::compute_camera_capture_orientation(front, sensor, physical).parse().unwrap_or(0)
}

/// Whether the phone was asked to report how it is held. It forgets that with the link.
#[derive(Debug, Default)]
struct Watch {
    /// The link it was asked over.
    asked: Option<u64>,
}

impl Watch {
    /// `link`: the number of the paired link while it is up. `Some(on)`: tell the phone.
    fn next(&mut self, wanted: bool, link: Option<u64>) -> Option<bool> {
        let now = link.filter(|_| wanted);
        let before = std::mem::replace(&mut self.asked, now);
        match (before, now) {
            _ if before == now => None,
            (_, Some(_)) => Some(true),
            (was, None) => (was == link).then_some(false),
        }
    }
}

struct Forward(Sender<(u64, CameraOrientationUpdate)>, u64);

impl CameraOrientationListener for Forward {
    fn on_orientation(&self, update: CameraOrientationUpdate) {
        let _ = self.0.try_send((self.1, update));
    }
}

pub struct Physical {
    me: Weak<Physical>,
    ctx: Ctx,
    watch: RefCell<Watch>,
    /// Closes when the phone has answered the last request to report.
    asking: RefCell<Option<Receiver<()>>>,
    degrees: Cell<u16>,
    /// `degrees` after [`SETTLE`].
    settled: Cell<u16>,
    settle_gen: Cell<u64>,
    sensors: Cell<Option<CameraSensors>>,
    /// The link over which they were asked for.
    learnt_over: Cell<Option<u64>>,
    feed: RefCell<Option<Arc<CameraOrientationSubscription>>>,
    /// Tagged with the client's number: what the previous phone sent last is dropped.
    tx: Sender<(u64, CameraOrientationUpdate)>,
}

impl Physical {
    pub fn new(ctx: &Ctx) -> Rc<Physical> {
        let (tx, rx) = async_channel::unbounded::<(u64, CameraOrientationUpdate)>();
        let p = Rc::new_cyclic(|me| Physical {
            me: me.clone(),
            ctx: ctx.clone(),
            watch: RefCell::default(),
            asking: RefCell::default(),
            degrees: Cell::new(0),
            settled: Cell::new(0),
            settle_gen: Cell::new(0),
            sensors: Cell::new(None),
            learnt_over: Cell::new(None),
            feed: RefCell::default(),
            tx,
        });
        let weak = Rc::downgrade(&p);
        glib::spawn_future_local(async move {
            while let Ok((client, update)) = rx.recv().await {
                let Some(p) = weak.upgrade() else { break };
                if client == p.ctx.hub.generation() {
                    p.heard(update);
                }
            }
        });
        let weak = Rc::downgrade(&p);
        ctx.hub.subscribe(move |ev| {
            let Some(p) = weak.upgrade() else { return };
            match ev {
                HubEvent::ClientChanged(_) => {
                    if let Some(f) = p.feed.take() {
                        f.cancel();
                    }
                    p.watch.take();
                }
                HubEvent::PhoneChanged => {
                    p.sensors.set(None);
                    p.learnt_over.set(None);
                    p.turned(0);
                }
                _ => {}
            }
        });
        p
    }

    /// The last angle the phone told, as the Mac shows it: 0 before there is one.
    pub fn degrees(&self) -> u16 {
        self.degrees.get()
    }

    /// The angle once the phone is held still.
    pub fn settled(&self) -> u16 {
        self.settled.get()
    }

    /// The angle for a picture that begins now.
    pub fn at_launch(&self) -> u16 {
        self.settle_gen.set(self.settle_gen.get() + 1);
        self.settled.set(self.degrees.get());
        self.degrees.get()
    }

    pub fn sensors(&self) -> Option<(u16, u16)> {
        self.sensors.get().map(|s| (s.back_orientation, s.front_orientation))
    }

    /// The phone's lens when it said that it has just one: `true` is the front one.
    pub fn only_lens(&self) -> Option<bool> {
        self.sensors.get().filter(|s| s.has_front != s.has_back).map(|s| s.has_front)
    }

    /// Asks once per link which lenses the phone has.
    fn learn(&self) {
        let link = self.ctx.state.with(|d| d.is_active().then_some(d.session.epoch));
        if self.sensors.get().is_some() || link.is_none() || self.learnt_over.replace(link) == link {
            return;
        }
        let me = self.me.clone();
        self.ctx.hub.call(
            |c| async move { c.get_camera_sensors().await },
            move |r| {
                if let (Some(p), Ok(s)) = (me.upgrade(), r) {
                    p.sensors.set(Some(s));
                    changed();
                }
            },
        );
    }

    /// Asks the phone to report, or to stop. Call it whenever the camera or the link changed.
    pub fn follow(&self, wanted: bool) {
        self.learn();
        self.ask(wanted);
    }

    /// Learns how the lenses are built in and, for Auto, how the phone is held. Never waits long: without an
    /// answer the usual lenses and the last angle are used.
    pub async fn prepare(self: Rc<Self>, auto: bool) {
        // Nothing is sent: it closes when the answer is there.
        let (answer, built_in) = async_channel::bounded::<()>(1);
        if self.sensors.get().is_none() {
            let me = self.me.clone();
            self.ctx.hub.call(
                |c| async move { c.get_camera_sensors().await },
                move |r| {
                    if let (Some(p), Ok(s)) = (me.upgrade(), r) {
                        p.sensors.set(Some(s));
                    }
                    drop(answer);
                },
            );
        } else {
            drop(answer);
        }
        self.ask(auto);
        let held = self.asking.borrow().clone();
        let both = std::pin::pin!(async {
            let _ = built_in.recv().await;
            if let Some(held) = held {
                let _ = held.recv().await;
            }
        });
        futures_util::future::select(both, glib::timeout_future(PATIENCE)).await;
    }

    fn ask(&self, wanted: bool) {
        let link = self.ctx.state.with(|d| d.is_active().then_some(d.session.epoch));
        let Some(on) = self.watch.borrow_mut().next(wanted, link) else { return };
        if on && self.feed.borrow().is_none() {
            if let Some(client) = self.ctx.hub.client() {
                let l = Arc::new(Forward(self.tx.clone(), self.ctx.hub.generation()));
                *self.feed.borrow_mut() = Some(client.subscribe_camera_orientation(l));
            }
        }
        let (answer, asking) = async_channel::bounded::<()>(1);
        self.asking.replace(Some(asking));
        let me = self.me.clone();
        self.ctx.hub.call(
            move |c| async move { c.set_camera_orientation_watch(on).await },
            move |r| {
                match (me.upgrade(), r) {
                    (Some(p), Ok(Some(o))) if on => p.told(o.physical_deg),
                    (_, Err(_)) if on => log::info!("the phone does not say how it is held"),
                    _ => {}
                }
                drop(answer);
            },
        );
    }

    fn heard(&self, update: CameraOrientationUpdate) {
        match update {
            CameraOrientationUpdate::Changed { orientation } => self.told(orientation.physical_deg),
            // The phone stopped by itself; the next `follow` over the new link asks again.
            CameraOrientationUpdate::Offline => {
                self.watch.take();
            }
        }
    }

    fn told(&self, degrees: u16) {
        // A late one after the camera stopped.
        if self.watch.borrow().asked.is_some() {
            self.turned(degrees);
        }
    }

    fn turned(&self, degrees: u16) {
        if self.degrees.replace(degrees) == degrees && self.settled.get() == degrees {
            return;
        }
        changed();
        let gen = self.settle_gen.get() + 1;
        self.settle_gen.set(gen);
        let me = self.me.clone();
        glib::timeout_add_local_once(SETTLE, move || {
            if let Some(p) = me.upgrade().filter(|p| p.settle_gen.get() == gen) {
                p.settled.set(p.degrees.get());
                changed();
            }
        });
    }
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

    // The tables of the Mac's CameraDisplayRotationTests; its steps are quarters.
    #[test]
    fn angles_snap_to_a_quarter() {
        for (angle, to) in [(0, 0), (44, 0), (45, 90), (80, 90), (134, 90), (135, 180), (359, 0), (400, 0)] {
            assert_eq!(quadrant(angle), to, "{angle}");
        }
    }

    #[test]
    fn a_back_camera_follows_the_phone_and_a_front_one_mirrors_it() {
        const BACK: [[u16; 4]; 4] = [[0, 1, 2, 3], [3, 0, 1, 2], [2, 3, 0, 1], [1, 2, 3, 0]];
        const FRONT: [[u16; 4]; 4] = [[0, 3, 2, 1], [1, 0, 3, 2], [2, 1, 0, 3], [3, 2, 1, 0]];
        for (front, table) in [(false, BACK), (true, FRONT)] {
            for (launch, row) in (0..).step_by(90).zip(table) {
                for (now, steps) in (0..).step_by(90).zip(row) {
                    assert_eq!(upright_turn(front, launch, now), steps * 90, "{front} {launch} {now}");
                }
            }
        }
        assert_eq!(upright_turn(false, 80, 359), 270, "both snap first");
    }

    #[test]
    fn the_server_turns_the_picture_upright() {
        assert_eq!(capture_angle(false, None, 0), 90);
        assert_eq!(capture_angle(true, None, 0), 270);
        assert_eq!(capture_angle(false, Some((90, 270)), 90), 180);
        assert_eq!(capture_angle(true, Some((90, 270)), 90), 180);
        assert_eq!(capture_angle(false, Some((0, 270)), 0), 0);
    }

    #[test]
    fn the_phone_reports_only_while_it_is_wanted() {
        let mut w = Watch::default();
        assert_eq!(w.next(false, Some(1)), None);
        assert_eq!(w.next(true, None), None, "no link yet");
        assert_eq!(w.next(true, Some(1)), Some(true));
        assert_eq!(w.next(true, Some(1)), None);
        assert_eq!(w.next(false, Some(1)), Some(false));
        assert_eq!(w.next(false, Some(1)), None);
        // The link drops and comes back as another one: the phone has forgotten.
        w.next(true, Some(1));
        assert_eq!(w.next(true, None), None);
        assert_eq!(w.next(true, Some(2)), Some(true));
        assert_eq!(w.next(true, Some(3)), Some(true));
        assert_eq!(w.next(false, Some(4)), None, "nothing to call off");
    }
}
