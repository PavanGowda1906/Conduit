//! Pairing by plugging the phone in ("trust this computer"): a phone on the cable already allowed this computer's adb
//! key, so plugging it in is the trust step (port of the Mac's `AutoConnectController` and `UsbAutoPairPolicy`).
//!
//! While nothing is paired there is no client to say which phone is plugged in, so a watcher of its own does.

use crate::client::error_text;
use crate::session::{self, SamePhone};
use crate::state::{Changes, PairedSummary, PairingActivity, StateData};
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, ConnectionProblem, PairedCredentials, StateSubscription, UsbCable, UsbPhonePresence, UsbPhoneState, UsbPhoneWatcher,
    UsbPresenceListener,
};
use conduit_platform::secrets::{PairedDevice, SecretStore};
use conduit_platform::settings::Settings;
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Who the phone on the cable is to this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Owner {
    InUse,
    /// Paired too, but not the one in use.
    Stored,
    /// Certainly none of the paired phones.
    Stranger,
    /// No phone, or nobody knows yet.
    Undecided,
}

fn owner(cable: &UsbCable, s: &Settings, in_use: Option<&str>) -> Owner {
    let serial = match cable {
        UsbCable::Unknown | UsbCable::Absent | UsbCable::Several(_) => return Owner::Undecided,
        UsbCable::Mine(_) => return Owner::InUse,
        UsbCable::Unproven(s) | UsbCable::Other(s) | UsbCable::Refused(s) => s,
    };
    match s.phones.iter().find(|p| p.usb_serial.as_ref() == Some(serial)) {
        Some(p) if in_use == Some(p.peer_id.as_str()) => Owner::InUse,
        Some(_) => Owner::Stored,
        None if matches!(cable, UsbCable::Unproven(_)) => Owner::Undecided,
        None => Owner::Stranger,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    /// Nothing is paired yet.
    First,
    /// The phone in use refuses this computer's key: it was paired again elsewhere.
    KeyRejected,
    /// A phone this computer never paired with, next to the paired ones: it is added.
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Paired,
    /// Conduit is off on the phone, or its user disconnected this computer.
    RefusedByPhone,
    /// The phone app is older than this way of pairing.
    Unsupported,
    Failed,
}

impl Outcome {
    fn of(e: &ConduitError) -> Outcome {
        match e {
            ConduitError::PermissionDenied { reason } if matches!(reason.as_str(), "phone_off" | "phone_paused") => Outcome::RefusedByPhone,
            ConduitError::InvalidArgument { reason } if reason == "unsupported" => Outcome::Unsupported,
            _ => Outcome::Failed,
        }
    }
}

const FAILURE_BACKOFF: [Duration; 3] = [Duration::from_secs(5), Duration::from_secs(20), Duration::from_secs(60)];
const REFUSAL_RETRY: Duration = Duration::from_secs(60);
/// A phone paired this recently is never paired again for a refused key: the hand-over from the watcher to the client
/// reads as an unplug, and must not loop.
const REPAIR_QUIET: Duration = Duration::from_secs(600);

/// What is known when a decision is due.
struct Now<'a> {
    enabled: bool,
    serial: Option<&'a str>,
    owner: Owner,
    paired: bool,
    key_rejected: bool,
    busy: bool,
    at: Instant,
}

/// When to pair. One state per plug: another serial, or an unplug, starts over. Within a plug it pairs at most once,
/// tries a failed attempt again (3 times), waits a minute after the phone's user said no, and stops for a phone app too
/// old to offer it.
#[derive(Default)]
struct Policy {
    serial: Option<String>,
    done: bool,
    failures: usize,
    in_flight: bool,
    not_before: Option<Instant>,
    last_paired: Option<(String, Instant)>,
    /// The phone the user just unpaired: left alone until it was seen plugged in and then unplugged.
    unpaired: Option<String>,
    unpaired_seen: bool,
}

impl Policy {
    /// Why an attempt should start now (it then counts as running).
    fn trigger(&mut self, now: &Now) -> Option<Trigger> {
        if let Some(gone) = &self.unpaired {
            if now.serial == Some(gone) {
                self.unpaired_seen = true;
            } else if now.serial.is_none() && self.unpaired_seen {
                self.unpaired = None;
            }
        }
        // A running attempt keeps its state: pairing itself drops the serial for a moment.
        if now.serial != self.serial.as_deref() && !self.in_flight {
            *self = Policy {
                serial: now.serial.map(str::to_owned),
                last_paired: self.last_paired.take(),
                unpaired: self.unpaired.take(),
                unpaired_seen: self.unpaired_seen,
                ..Policy::default()
            };
        }
        let serial = now.serial?;
        let waiting = self.not_before.is_some_and(|t| now.at < t);
        if self.unpaired.as_deref() == Some(serial) || !now.enabled || now.busy || self.in_flight || self.done || waiting {
            return None;
        }
        let why = match now.owner {
            _ if !now.paired => Trigger::First,
            Owner::Stranger => Trigger::New,
            Owner::InUse if now.key_rejected => {
                let just_paired = |(s, at): &(String, Instant)| s == serial && now.at.duration_since(*at) < REPAIR_QUIET;
                if self.last_paired.as_ref().is_some_and(just_paired) {
                    return None;
                }
                Trigger::KeyRejected
            }
            _ => return None,
        };
        self.in_flight = true;
        Some(why)
    }

    /// The user unpaired while `serial` (if any) was plugged in.
    fn user_unpaired(&mut self, serial: Option<String>) {
        self.unpaired = serial;
        self.unpaired_seen = false;
    }

    fn finished(&mut self, outcome: Outcome, serial: &str, at: Instant) {
        self.in_flight = false;
        match outcome {
            Outcome::Paired => {
                self.done = true;
                self.last_paired = Some((serial.to_owned(), at));
            }
            Outcome::Unsupported => self.done = true,
            Outcome::RefusedByPhone => self.not_before = Some(at + REFUSAL_RETRY),
            Outcome::Failed => {
                self.failures += 1;
                match FAILURE_BACKOFF.get(self.failures - 1) {
                    Some(wait) if self.failures < FAILURE_BACKOFF.len() => self.not_before = Some(at + *wait),
                    _ => self.done = true,
                }
            }
        }
    }
}

struct AutoPair {
    ctx: Ctx,
    policy: RefCell<Policy>,
    watcher: RefCell<Option<Watcher>>,
    watcher_starting: Cell<bool>,
    /// The phone the watcher reports; only used while there is no client.
    seen: RefCell<Option<String>>,
    busy: Cell<bool>,
    retry: RefCell<Option<glib::SourceId>>,
    /// The last thing that happened, for the line in Settings.
    summary: RefCell<Option<String>>,
}

struct Watcher {
    adb: Arc<UsbPhoneWatcher>,
    feed: Arc<StateSubscription>,
}

struct Feed(tokio::sync::mpsc::UnboundedSender<UsbPhonePresence>);

impl UsbPresenceListener for Feed {
    fn on_usb_presence(&self, presence: UsbPhonePresence) {
        let _ = self.0.send(presence);
    }
}

thread_local! {
    static AUTO: RefCell<Option<Rc<AutoPair>>> = const { RefCell::new(None) };
}

/// What Settings says once the phone was set up after a pairing over the cable, as on the Mac.
fn setup_line(phone: &str, left: Option<&str>) -> String {
    match left {
        None => format!("Paired with {phone} over USB and set it up"),
        Some(left) => format!("Paired with {phone}. Still needs on the phone: {left}"),
    }
}

fn running() -> Option<Rc<AutoPair>> {
    AUTO.with(|a| a.borrow().clone())
}

pub fn start(ctx: &Ctx) {
    let me = Rc::new(AutoPair {
        ctx: ctx.clone(),
        policy: RefCell::default(),
        watcher: RefCell::default(),
        watcher_starting: Cell::new(false),
        seen: RefCell::default(),
        busy: Cell::new(false),
        retry: RefCell::default(),
        summary: RefCell::default(),
    });
    AUTO.with(|a| a.replace(Some(Rc::clone(&me))));
    let weak = Rc::downgrade(&me);
    ctx.state.listen(move |_, ch| {
        if ch.contains(Changes::USB | Changes::PAIRING | Changes::SESSION | Changes::SETTINGS | Changes::CAPS) {
            if let Some(me) = weak.upgrade() {
                // Not inside the update: an attempt changes the state itself.
                glib::idle_add_local_once(move || me.evaluate());
            }
        }
    });
}

/// `peer` is about to be unpaired: while its phone stays plugged in it is not paired again.
pub fn will_unpair(ctx: &Ctx, peer: &str) {
    let Some(me) = running() else { return };
    let (cable, in_use) = ctx.state.with(|d| (d.usb_cable.clone(), d.paired_summary().map(|p| p.peer_id.clone())));
    let mine = in_use.as_deref() == Some(peer);
    let own = ctx.settings.borrow().phone(peer).and_then(|p| p.usb_serial.clone());
    let serial = cable.serial().map(str::to_owned).filter(|s| mine || own.as_ref() == Some(s));
    if mine {
        me.say("Unpaired. Unplug and plug the phone in again to pair it automatically.".into());
    }
    if mine || serial.is_some() {
        me.policy.borrow_mut().user_unpaired(serial);
    }
}

/// The line under the switch.
pub fn status() -> String {
    let said = running().and_then(|me| me.summary.borrow().clone());
    said.unwrap_or_else(|| "Plugging in your phone pairs it with no QR code (USB debugging must allow this computer)".into())
}

impl AutoPair {
    fn say(&self, line: String) {
        self.summary.replace(Some(line));
        self.ctx.state.touch(Changes::SETTINGS);
    }

    fn evaluate(self: &Rc<Self>) {
        let has_client = self.ctx.hub.has_client();
        let now = self.ctx.state.with(|d| self.now(d, has_client));
        let Some((serial, owner, paired, key_rejected, busy)) = now else { return self.stop_watcher() };
        if !paired && !has_client {
            self.start_watcher();
        } else {
            self.stop_watcher();
        }
        let at = Instant::now();
        let now = Now {
            enabled: self.ctx.settings.borrow().auto_pair_over_usb,
            serial: serial.as_deref(),
            owner,
            paired,
            key_rejected,
            busy: busy || self.busy.get(),
            at,
        };
        let why = self.policy.borrow_mut().trigger(&now);
        match (why, serial) {
            (Some(why), Some(serial)) => self.pair(why, serial),
            _ => self.look_again(at),
        }
    }

    /// `None` until it is known what is paired, and while the keys are out of reach: a new one could not be kept.
    #[allow(clippy::type_complexity)]
    fn now(&self, d: &StateData, has_client: bool) -> Option<(Option<String>, Owner, bool, bool, bool)> {
        let paired = d.paired.as_ref()?.is_some();
        if d.keyring.is_some() {
            return None;
        }
        let in_use = d.paired_summary().map(|p| p.peer_id.as_str());
        let (serial, owner) = if has_client {
            (d.usb_cable.serial().map(str::to_owned), owner(&d.usb_cable, &self.ctx.settings.borrow(), in_use))
        } else {
            (self.seen.borrow().clone(), Owner::Undecided)
        };
        let rejected = d.session.problem == Some(ConnectionProblem::AuthRejected);
        Some((serial, owner, paired, rejected, d.pairing != PairingActivity::Idle))
    }

    fn look_again(self: &Rc<Self>, at: Instant) {
        if let Some(id) = self.retry.take() {
            id.remove();
        }
        let Some(wait) = self.policy.borrow().not_before.and_then(|t| t.checked_duration_since(at)).filter(|w| !w.is_zero()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(wait + Duration::from_millis(100), move || {
            if let Some(me) = weak.upgrade() {
                me.retry.take();
                me.evaluate();
            }
        });
        self.retry.replace(Some(id));
    }

    fn pair(self: &Rc<Self>, why: Trigger, serial: String) {
        let Some(adb) = self.ctx.adb().map(|a| a.path().as_path().to_string_lossy().into_owned()) else {
            return self.policy.borrow_mut().finished(Outcome::Failed, &serial, Instant::now());
        };
        log::info!("pairing over the cable: {why:?}");
        self.busy.set(true);
        self.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Pairing);
        let me = Rc::clone(self);
        let on = serial.clone();
        self.ctx.hub.spawn(async move { pair_and_store(adb, on).await }, move |r| {
            me.busy.set(false);
            let outcome = match r {
                Ok(new) => {
                    me.paired(new, &serial);
                    Outcome::Paired
                }
                Err(e) => {
                    me.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                    let outcome = Outcome::of(&e);
                    log::info!("not paired over the cable: {outcome:?}");
                    if outcome == Outcome::Failed {
                        log::debug!("pairing over the cable: {}", error_text(&e));
                    }
                    outcome
                }
            };
            me.policy.borrow_mut().finished(outcome, &serial, Instant::now());
            me.evaluate();
        });
    }

    fn paired(self: &Rc<Self>, new: PairedSummary, serial: &str) {
        let (peer, name) = (new.peer_id.clone(), new.name.clone());
        let phone = if name.trim().is_empty() { "your phone".to_owned() } else { name };
        let (in_use, same) = session::after_auto_pairing(&self.ctx, new, serial.to_owned());
        self.say(format!("Paired with {phone} over USB"));
        let (me, named) = (Rc::downgrade(self), phone.clone());
        crate::ui::settings::phone_setup::after_pairing(&self.ctx, serial, move |left| {
            let Some(me) = me.upgrade() else { return };
            me.say(setup_line(&named, left.as_deref()));
            session::refresh_phone_info(&me.ctx);
        });
        self.ctx.toasts.note(
            &format!("Paired with {phone}"),
            if in_use {
                "It reconnects by itself over USB or Wi-Fi from now on."
            } else {
                "Your other phone stays in use. Switch phones in Settings."
            },
        );
        if let SamePhone::Ask { peer: old, name } = same {
            crate::ui::pairing::ask_same_phone(&self.ctx, old, &name, peer);
        }
    }

    fn start_watcher(self: &Rc<Self>) {
        if self.watcher.borrow().is_some() || self.watcher_starting.get() {
            return;
        }
        let Some(adb) = self.ctx.adb().map(|a| a.path().as_path().to_string_lossy().into_owned()) else { return };
        self.watcher_starting.set(true);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let me = Rc::clone(self);
        self.ctx.hub.spawn_blocking(
            move || {
                let adb = UsbPhoneWatcher::new(adb).ok()?;
                let feed = adb.subscribe(Arc::new(Feed(tx)));
                Some(Watcher { adb, feed })
            },
            move |w| {
                me.watcher_starting.set(false);
                me.watcher.replace(w);
                me.evaluate(); // it may not be needed any more
            },
        );
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(p) = rx.recv().await {
                let Some(me) = weak.upgrade() else { return };
                if p.state == UsbPhoneState::Unknown || me.ctx.hub.has_client() {
                    continue;
                }
                let serial = p.serial.filter(|_| p.state == UsbPhoneState::Present);
                if *me.seen.borrow() != serial {
                    me.seen.replace(serial);
                    me.evaluate();
                }
            }
        });
    }

    fn stop_watcher(&self) {
        let Some(w) = self.watcher.take() else { return };
        self.seen.take();
        w.feed.cancel();
        // Dropping it ends its runtime: not on this thread.
        self.ctx.hub.spawn_blocking(
            move || {
                w.adb.stop();
                drop(w);
            },
            |()| {},
        );
    }
}

async fn pair_and_store(adb: String, serial: String) -> Result<PairedSummary, ConduitError> {
    let creds = conduit_ffi::pair_over_usb(adb, serial, crate::ui::pairing::host_name()).await?;
    let PairedCredentials { session_key, peer_id, device_name, .. } = creds;
    let dev = PairedDevice { secret: Zeroizing::new(session_key), peer_id, name: device_name, last_lan_host: None };
    let store = SecretStore::open().await;
    store.save_phone(&dev).await.map_err(|e| ConduitError::Transport { message: format!("the key couldn't be stored: {e}") })?;
    let _ = store.remove_unreadable_legacy().await;
    Ok(PairedSummary { peer_id: dev.peer_id.clone(), name: dev.name.clone(), last_lan_host: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Mac's test cases (`UsbAutoPairPolicyTests`), in seconds after a start.
    struct Bench {
        p: Policy,
        t0: Instant,
        on: bool,
    }

    impl Bench {
        fn new() -> Bench {
            Bench { p: Policy::default(), t0: Instant::now(), on: true }
        }

        fn at(&self, s: u64) -> Instant {
            self.t0 + Duration::from_secs(s)
        }

        fn ask(&mut self, s: u64, serial: Option<&str>, owner: Owner, paired: bool, key_rejected: bool, busy: bool) -> Option<Trigger> {
            let at = self.at(s);
            self.p.trigger(&Now { enabled: self.on, serial, owner, paired, key_rejected, busy, at })
        }

        /// Nothing is paired yet.
        fn plug(&mut self, s: u64, serial: Option<&str>) -> Option<Trigger> {
            self.ask(s, serial, Owner::Undecided, false, false, false)
        }

        fn end(&mut self, s: u64, outcome: Outcome, serial: &str) {
            let at = self.at(s);
            self.p.finished(outcome, serial, at);
        }
    }

    const FIRST: Option<Trigger> = Some(Trigger::First);

    #[test]
    fn the_line_says_what_the_phone_still_needs() {
        assert_eq!(setup_line("Galaxy", None), "Paired with Galaxy over USB and set it up");
        assert_eq!(
            setup_line("your phone", Some("Notification access, All Files Access")),
            "Paired with your phone. Still needs on the phone: Notification access, All Files Access"
        );
    }

    #[test]
    fn plugging_in_pairs_once() {
        let mut b = Bench::new();
        assert_eq!(b.plug(0, None), None);
        assert_eq!(b.plug(0, Some("P1")), FIRST);
        assert_eq!(b.plug(0, Some("P1")), None, "it is under way");
        b.end(0, Outcome::Paired, "P1");
        assert_eq!(b.ask(600, Some("P1"), Owner::InUse, true, true, false), None, "done for this plug");
    }

    #[test]
    fn a_new_phone_is_added_and_never_counts_as_the_lost_key_of_the_one_in_use() {
        let mut b = Bench::new();
        assert_eq!(b.ask(0, Some("N1"), Owner::Stranger, true, true, false), Some(Trigger::New));
        b.end(0, Outcome::Paired, "N1");
        assert_eq!(b.ask(1, Some("N1"), Owner::Stored, true, true, false), None);
    }

    #[test]
    fn a_stored_phone_and_an_undecided_one_are_left_alone() {
        let mut b = Bench::new();
        for rejected in [false, true] {
            assert_eq!(b.ask(0, Some("S1"), Owner::Stored, true, rejected, false), None);
            assert_eq!(b.ask(0, Some("S1"), Owner::Undecided, true, rejected, false), None);
        }
        assert_eq!(b.ask(1, Some("S1"), Owner::Stranger, true, false, false), Some(Trigger::New));
    }

    #[test]
    fn the_phone_in_use_is_paired_again_only_when_it_refuses_the_key() {
        let mut b = Bench::new();
        assert_eq!(b.ask(0, Some("P1"), Owner::InUse, true, false, false), None);
        assert_eq!(b.ask(0, Some("P1"), Owner::InUse, true, true, false), Some(Trigger::KeyRejected));
    }

    #[test]
    fn no_loop_across_the_hand_over_to_the_client() {
        for pairing_reads_as_unplugged in [false, true] {
            let mut b = Bench::new();
            assert_eq!(b.plug(0, Some("P1")), FIRST);
            if pairing_reads_as_unplugged {
                assert_eq!(b.ask(1, None, Owner::InUse, true, false, true), None);
            }
            b.end(1, Outcome::Paired, "P1");
            assert_eq!(b.ask(2, None, Owner::InUse, true, false, false), None);
            assert_eq!(b.ask(4, Some("P1"), Owner::InUse, true, true, false), None);
            // Much later: it really was paired elsewhere.
            assert_eq!(b.ask(700, None, Owner::InUse, true, true, false), None);
            assert_eq!(b.ask(701, Some("P1"), Owner::InUse, true, true, false), Some(Trigger::KeyRejected));
        }
    }

    #[test]
    fn unpairing_holds_until_the_cable_was_out() {
        let mut b = Bench::new();
        b.p.user_unpaired(Some("P1".into()));
        assert_eq!(b.plug(0, None), None, "the watcher starts and knows nothing yet");
        assert_eq!(b.plug(2, Some("P1")), None);
        assert_eq!(b.plug(3600, Some("P1")), None);
        assert_eq!(b.plug(3601, Some("P2")), FIRST, "another phone");
        b.end(3601, Outcome::Failed, "P2");
        assert_eq!(b.plug(3700, None), None);
        assert_eq!(b.plug(3710, Some("P1")), FIRST);
        let mut b = Bench::new();
        b.p.user_unpaired(None);
        assert_eq!(b.plug(0, Some("P1")), FIRST);
    }

    #[test]
    fn the_switch_and_other_pairings_are_respected() {
        let mut b = Bench::new();
        b.on = false;
        assert_eq!(b.plug(0, Some("P1")), None);
        b.on = true;
        assert_eq!(b.ask(0, Some("P1"), Owner::Undecided, false, false, true), None);
        assert_eq!(b.plug(0, Some("P1")), FIRST);
    }

    #[test]
    fn failures_wait_longer_then_stop_until_the_next_plug() {
        let mut b = Bench::new();
        assert_eq!(b.plug(0, Some("P1")), FIRST);
        b.end(0, Outcome::Failed, "P1");
        assert_eq!(b.plug(4, Some("P1")), None);
        assert_eq!(b.plug(5, Some("P1")), FIRST);
        b.end(5, Outcome::Failed, "P1");
        assert_eq!(b.plug(24, Some("P1")), None);
        assert_eq!(b.plug(25, Some("P1")), FIRST);
        b.end(25, Outcome::Failed, "P1");
        assert_eq!(b.plug(4000, Some("P1")), None);
        assert_eq!(b.plug(4000, None), None);
        assert_eq!(b.plug(4000, Some("P1")), FIRST);
    }

    #[test]
    fn a_no_on_the_phone_waits_a_minute_and_an_old_app_is_not_asked_again() {
        let mut b = Bench::new();
        assert_eq!(b.plug(0, Some("P1")), FIRST);
        b.end(0, Outcome::RefusedByPhone, "P1");
        assert_eq!(b.plug(59, Some("P1")), None);
        assert_eq!(b.plug(60, Some("P1")), FIRST);
        b.end(60, Outcome::Unsupported, "P1");
        assert_eq!(b.plug(3600, Some("P1")), None);
        assert_eq!(b.plug(3600, Some("P2")), FIRST, "a different phone starts fresh");
    }

    #[test]
    fn reasons_from_the_core() {
        let denied = |r: &str| Outcome::of(&ConduitError::PermissionDenied { reason: r.into() });
        let invalid = |r: &str| Outcome::of(&ConduitError::InvalidArgument { reason: r.into() });
        assert_eq!((denied("phone_off"), denied("phone_paused"), denied("x")), (Outcome::RefusedByPhone, Outcome::RefusedByPhone, Outcome::Failed));
        assert_eq!((invalid("unsupported"), invalid("serial")), (Outcome::Unsupported, Outcome::Failed));
        assert_eq!(Outcome::of(&ConduitError::Timeout), Outcome::Failed);
    }

    #[test]
    fn who_is_on_the_cable() {
        let mut s = Settings::default();
        s.phone_entry("a").usb_serial = Some("S1".into());
        s.phone_entry("b").usb_serial = Some("S2".into());
        let who = |c: UsbCable| owner(&c, &s, Some("a"));
        assert_eq!(who(UsbCable::Absent), Owner::Undecided);
        assert_eq!(who(UsbCable::Several(2)), Owner::Undecided);
        assert_eq!(who(UsbCable::Mine("S9".into())), Owner::InUse);
        assert_eq!(who(UsbCable::Refused("S1".into())), Owner::InUse);
        assert_eq!(who(UsbCable::Unproven("S2".into())), Owner::Stored);
        assert_eq!(who(UsbCable::Unproven("S9".into())), Owner::Undecided);
        assert_eq!(who(UsbCable::Refused("S9".into())), Owner::Stranger);
        assert_eq!(who(UsbCable::Other("S9".into())), Owner::Stranger);
    }
}
