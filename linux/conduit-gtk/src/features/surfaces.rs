//! The phone app's Mirror, PC Mode and Camera tiles (`PhoneSurfacesController.swift` on the Mac): tells the
//! phone what runs and what could start here, and presses the same buttons as the tray menu when it asks.
//! The phone only asks to be shown, so this needs no permission.

use crate::client::HubEvent;
use crate::scrcpy_ui;
use crate::shortcuts::handlers;
use crate::ui::{home, Ctx};
use conduit_ffi::surfaces::{PhoneRequest, PhoneSurface, PhoneSurfacesState};
use conduit_ffi::{StateSubscription, WirelessLens};
use gtk::{glib, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Which requests of the phone mean pressing the button here. A request names the state it wants, so the
/// same one twice changes nothing.
#[derive(Default)]
struct Ask {
    last: Vec<(PhoneSurface, Instant)>,
}

impl Ask {
    /// A window that is only just opening may not count as running yet: a second tap must not press again.
    const PAUSE: Duration = Duration::from_secs(1);

    fn presses(&mut self, surface: PhoneSurface, on: bool, state: &PhoneSurfacesState, now: Instant) -> bool {
        if on == state.running.contains(&surface) || (on && !state.can.contains(&surface)) {
            return false;
        }
        if self.last.iter().any(|(s, at)| *s == surface && now.duration_since(*at) < Self::PAUSE) {
            return false;
        }
        self.last.retain(|(s, _)| *s != surface);
        self.last.push((surface, now));
        true
    }
}

/// What the phone in this session knows. Every change of session starts afresh.
#[derive(Debug, Default)]
struct Told {
    /// Its epoch, `None` while not connected. Moving from Wi-Fi to the cable gives a new one without a gap.
    session: Option<u64>,
    state: Option<PhoneSurfacesState>,
    /// Its app is older than this: it is not asked again in this session.
    too_old: bool,
    sending: Option<u64>,
    number: u64,
}

impl Told {
    /// The session as it is now; a phone that lost its own copy with the old one is told again.
    fn session(&mut self, session: Option<u64>) {
        if self.session != session {
            self.afresh(session);
        }
    }

    fn afresh(&mut self, session: Option<u64>) {
        *self = Told { session, number: self.number, ..Told::default() };
    }

    /// The number of the message to send now, if there is something new to say.
    fn next(&mut self, now: &PhoneSurfacesState) -> Option<u64> {
        if self.session.is_none() || self.too_old || self.sending.is_some() || self.state.as_ref() == Some(now) {
            return None;
        }
        self.number += 1;
        self.sending = Some(self.number);
        self.sending
    }

    /// `understood`: `None` when it did not arrive. True: look again for what happened meanwhile.
    fn sent(&mut self, number: u64, state: PhoneSurfacesState, understood: Option<bool>) -> bool {
        if self.sending != Some(number) {
            return false;
        }
        self.sending = None;
        match understood {
            Some(true) => self.state = Some(state),
            Some(false) => self.too_old = true,
            None => {}
        }
        understood == Some(true)
    }
}

pub struct Surfaces {
    ctx: Ctx,
    sub: RefCell<Option<Arc<StateSubscription>>>,
    requests: async_channel::Sender<(u64, PhoneRequest)>,
    ask: RefCell<Ask>,
    told: RefCell<Told>,
}

impl Surfaces {
    pub fn start(ctx: &Ctx) -> Rc<Self> {
        let (requests, asked) = async_channel::unbounded();
        let this = Rc::new(Surfaces {
            ctx: ctx.clone(),
            sub: RefCell::new(None),
            requests,
            ask: RefCell::default(),
            told: RefCell::default(),
        });
        if crate::design::demo::enabled() {
            return this;
        }
        let weak = Rc::downgrade(&this);
        glib::spawn_future_local(async move {
            while let Ok((generation, request)) = asked.recv().await {
                let Some(this) = weak.upgrade() else { return };
                if generation != this.ctx.hub.generation() {
                    continue;
                }
                match request {
                    PhoneRequest::Show { surface, on } => this.on_request(surface, on),
                    PhoneRequest::Lens(lens) => home::switch_camera(lens == WirelessLens::Front),
                }
            }
        });
        let weak = Rc::downgrade(&this);
        ctx.hub.subscribe(move |ev| {
            if let (Some(this), HubEvent::ClientChanged(alive)) = (weak.upgrade(), ev) {
                this.attach(*alive);
            }
        });
        if ctx.hub.has_client() {
            this.attach(true);
        }
        let weak = Rc::downgrade(&this);
        ctx.state.listen(move |d, _| {
            let Some(this) = weak.upgrade() else { return };
            this.told.borrow_mut().session(d.is_active().then_some(d.session.epoch));
            this.look_soon();
        });
        this
    }

    fn attach(&self, alive: bool) {
        if let Some(s) = self.sub.borrow_mut().take() {
            s.cancel();
        }
        let session = self.told.borrow().session;
        self.told.borrow_mut().afresh(session);
        let Some(client) = self.ctx.hub.client().filter(|_| alive) else { return };
        let (tx, generation) = (self.requests.clone(), self.ctx.hub.generation());
        let sub = client.subscribe_surface_requests(move |request| {
            let _ = tx.try_send((generation, request));
        });
        *self.sub.borrow_mut() = Some(sub);
    }

    fn now(&self) -> PhoneSurfacesState {
        let mut s = PhoneSurfacesState::default();
        let scrcpy = scrcpy_ui::get(&self.ctx);
        if self.ctx.state.with(|d| d.is_active()) || home::adb_available(&self.ctx) {
            s.can.extend([PhoneSurface::Mirror, PhoneSurface::Camera]);
        }
        match scrcpy.blocker() {
            None => s.can.push(PhoneSurface::PcMode),
            Some(why) => s.why = why,
        }
        for (surface, on) in [
            (PhoneSurface::Mirror, home::mirror_on()),
            (PhoneSurface::PcMode, scrcpy.pcmode.is_busy()),
            (PhoneSurface::Camera, home::camera_on()),
        ] {
            if on {
                s.running.push(surface);
            }
        }
        s.lens = home::switchable_lens().map(|front| if front { WirelessLens::Front } else { WirelessLens::Back });
        s
    }

    /// After the change that is being told right now.
    fn look_soon(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(this) = weak.upgrade() {
                this.look();
            }
        });
    }

    fn look(self: &Rc<Self>) {
        let Some(client) = self.ctx.hub.client() else { return };
        let now = self.now();
        let Some(number) = self.told.borrow_mut().next(&now) else { return };
        let weak = Rc::downgrade(self);
        let state = now.clone();
        self.ctx.hub.spawn(async move { client.send_phone_surfaces(state).await.ok() }, move |understood| {
            let Some(this) = weak.upgrade() else { return };
            let again = this.told.borrow_mut().sent(number, now, understood);
            if again {
                this.look();
            }
        });
    }

    fn on_request(&self, surface: PhoneSurface, on: bool) {
        let state = self.now();
        if !self.ask.borrow_mut().presses(surface, on, &state, Instant::now()) {
            return;
        }
        match surface {
            PhoneSurface::Mirror => self.ctx.app.activate_action("mirror-toggle", None),
            PhoneSurface::PcMode => handlers::toggle_pc_mode(&self.ctx),
            PhoneSurface::Camera => scrcpy_ui::get(&self.ctx).camera.toggle(),
        }
    }
}

/// Looks again whenever a mirror, PC Mode or a camera starts or stops. Called by the scrcpy controller:
/// creating that one from here would start it before the features exist.
pub fn follow(scrcpy: &scrcpy_ui::Scrcpy) {
    scrcpy.changed.add(|| {
        if let Some(f) = super::existing() {
            f.surfaces.look_soon();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use PhoneSurface::{Camera, Mirror, PcMode};

    fn state(can: &[PhoneSurface], running: &[PhoneSurface]) -> PhoneSurfacesState {
        PhoneSurfacesState { can: can.to_vec(), running: running.to_vec(), ..PhoneSurfacesState::default() }
    }

    #[test]
    fn the_same_request_twice_presses_once() {
        let (mut ask, t) = (Ask::default(), Instant::now());
        let (idle, open) = (state(&[Mirror, Camera], &[]), state(&[Mirror, Camera], &[Mirror]));
        assert!(ask.presses(Mirror, true, &idle, t));
        assert!(!ask.presses(Mirror, true, &idle, t + Duration::from_millis(300)), "it is only just opening");
        assert!(ask.presses(Camera, true, &idle, t), "one does not hold up another");
        assert!(!ask.presses(Mirror, true, &open, t + Duration::from_secs(5)));
        assert!(ask.presses(Mirror, false, &open, t + Duration::from_secs(6)));
        assert!(!ask.presses(Mirror, false, &idle, t + Duration::from_secs(9)));
    }

    #[test]
    fn what_cannot_start_is_not_pressed_but_always_stops() {
        let (mut ask, t) = (Ask::default(), Instant::now());
        assert!(!ask.presses(PcMode, true, &state(&[Mirror], &[]), t));
        assert!(ask.presses(PcMode, false, &state(&[], &[PcMode]), t));
    }

    #[test]
    fn the_phone_is_told_once_per_change_and_session() {
        let (a, b) = (state(&[Mirror], &[]), state(&[Mirror], &[Mirror]));
        let mut told = Told::default();
        assert_eq!(told.next(&a), None, "not connected");
        told.session(Some(1));
        let first = told.next(&a).expect("news");
        assert_eq!(told.next(&b), None, "one at a time");
        assert!(told.sent(first, a.clone(), Some(true)), "look again");
        told.session(Some(1));
        assert_eq!(told.next(&a), None, "nothing new in the same session");
        let second = told.next(&b).expect("a change");
        told.session(Some(2)); // from Wi-Fi to the cable, connected all the while
        assert!(!told.sent(second, b.clone(), Some(true)), "an answer from the session before");
        let third = told.next(&b).expect("a new session is told again");
        assert!(!told.sent(third, b.clone(), None));
        let fourth = told.next(&b).expect("it did not arrive");
        assert!(!told.sent(fourth, b.clone(), Some(false)));
        assert_eq!(told.next(&a), None, "an old phone app is not asked again");
    }
}
