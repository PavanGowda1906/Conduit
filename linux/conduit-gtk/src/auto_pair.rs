//! Pairing by plugging the phone in ("trust this computer"): a phone on the cable already allowed this computer's adb
//! key, so plugging it in is the trust step (port of the Mac's `AutoConnectController` and `UsbAutoPairPolicy`).
//!
//! While nothing is paired there is no client to say which phone is plugged in, so a watcher of its own does. It also
//! says what a new phone still needs, for the guide on Home (`ui/first_steps.rs`).

use crate::client::error_text;
use crate::session::{self, SamePhone};
use crate::state::{Changes, PairedSummary, PairingActivity, StateData};
use crate::ui::Ctx;
use conduit_ffi::{
    ConduitError, ConnectionProblem, NewUsbPhone, NewUsbPhoneListener, PairedCredentials, StateSubscription, UsbCable, UsbPhonePresence,
    UsbPhoneState, UsbPhoneWatcher, UsbPresenceListener,
};
use conduit_platform::secrets::{PairedDevice, SecretStore};
use conduit_platform::settings::Settings;
use conduit_scrcpy::first_steps::{self, Cable, PhoneMaker, Work};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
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
        match reason(e) {
            Some("phone_off" | "phone_paused") => Outcome::RefusedByPhone,
            Some("unsupported") => Outcome::Unsupported,
            _ => Outcome::Failed,
        }
    }
}

/// The core's word for why the phone did not pair, where it has one.
fn reason(e: &ConduitError) -> Option<&str> {
    match e {
        ConduitError::PermissionDenied { reason } => Some(reason).filter(|r| matches!(r.as_str(), "phone_off" | "phone_paused")),
        ConduitError::InvalidArgument { reason } => Some(reason).filter(|r| *r == "unsupported"),
        _ => None,
    }
    .map(String::as_str)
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

    /// The user asks for it: nothing that kept Conduit from pairing by itself counts any more.
    fn user_asked(&mut self) {
        self.unpaired = None;
        self.done = false;
        self.failures = 0;
        self.not_before = None;
    }

    /// Conduit does not pair `serial` by itself any more, until it is plugged in again or the user asks.
    fn is_left_alone(&self, serial: &str) -> bool {
        let paired = self.last_paired.as_ref().is_some_and(|(s, _)| s == serial);
        self.unpaired.as_deref() == Some(serial) || (self.serial.as_deref() == Some(serial) && self.done && !paired)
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
    /// What the phone on the cable still needs, while this computer has none.
    news: RefCell<NewUsbPhone>,
    /// Getting the phone app onto it.
    install: RefCell<Work>,
    /// Counts the waits for a switch on the phone: only the last one goes on.
    waits_for_switch: Cell<u32>,
    /// Why the last attempt to pair ended, once Conduit does not go on by itself.
    problem: Cell<Option<&'static str>>,
    /// It can't be paired before somebody types its PIN: it was restarted.
    waits_for_pin: Cell<bool>,
    /// The phone this was so for, until it is paired or gone: its screen may be shown.
    behind_pin: RefCell<Option<String>>,
}

struct Watcher {
    adb: Arc<UsbPhoneWatcher>,
    feeds: [Arc<StateSubscription>; 2],
}

/// Both of the watcher's feeds, in the order they were sent.
enum Seen {
    Phone(UsbPhonePresence),
    New(NewUsbPhone),
}

struct Feed(tokio::sync::mpsc::UnboundedSender<Seen>);

impl UsbPresenceListener for Feed {
    fn on_usb_presence(&self, presence: UsbPhonePresence) {
        let _ = self.0.send(Seen::Phone(presence));
    }
}

impl NewUsbPhoneListener for Feed {
    fn on_new_usb_phone(&self, phone: NewUsbPhone) {
        let _ = self.0.send(Seen::New(phone));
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
        news: RefCell::new(NewUsbPhone::Unknown),
        install: RefCell::default(),
        waits_for_switch: Cell::new(0),
        problem: Cell::new(None),
        waits_for_pin: Cell::new(false),
        behind_pin: RefCell::default(),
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

/// The app on the phone in use was replaced (`phone_app_update`), its pairing with it. `true` once it is paired. A phone that just got it may need a second try.
pub async fn pair_replaced(serial: &str, old: &str) -> bool {
    let Some(me) = running() else { return false };
    let in_use = || me.ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()));
    for wait in [0, 3, 8] {
        glib::timeout_future(Duration::from_secs(wait)).await;
        // It may have been noticed and paired by itself meanwhile.
        if !me.busy.get() && in_use().as_deref() == Some(old) {
            me.pair(Trigger::KeyRejected, serial.to_owned());
        }
        while me.busy.get() {
            glib::timeout_future(Duration::from_millis(100)).await;
        }
        if in_use().is_some_and(|now| now != old) {
            return true;
        }
    }
    false
}

/// The line under the switch.
pub fn status() -> String {
    let said = running().and_then(|me| me.summary.borrow().clone());
    said.unwrap_or_else(|| "Plugging in your phone pairs it with no QR code (USB debugging must allow this computer)".into())
}

// ---- The guide on Home --------------------------------------------------------------------------------

/// The phone app this copy of Conduit brings.
pub fn phone_app() -> Option<PathBuf> {
    first_steps::phone_app(std::env::var_os("CONDUIT_PHONE_APP").map(PathBuf::from), &first_steps::PACKAGES)
}

/// What is on the cable and what is being done about it. `maker`: who made what is plugged in.
pub fn guide(ctx: &Ctx, maker: Option<PhoneMaker>) -> (Cable, Work) {
    let Some(me) = running() else { return (Cable::Nothing(maker), Work::None) };
    let cable = match &*me.news.borrow() {
        _ if ctx.adb().is_none() => Cable::NoAdb,
        NewUsbPhone::Unknown | NewUsbPhone::Nothing => Cable::Nothing(maker),
        NewUsbPhone::AsksForPermission => Cable::AsksForPermission,
        NewUsbPhone::NoAccess => Cable::NoAccess,
        NewUsbPhone::Checking => Cable::Checking,
        NewUsbPhone::NeedsApp { model, .. } => Cable::NeedsApp { model: model.clone() },
        NewUsbPhone::Several => Cable::Several,
        NewUsbPhone::Ready => Cable::Ready,
    };
    let work = match cable {
        Cable::Ready if me.waits_for_pin.get() => Work::WaitsForPin,
        Cable::Ready => me.waits().map_or(Work::Pairing, |why| Work::PairingWaits(why.to_owned())),
        _ => me.install.borrow().clone(),
    };
    (cable, work)
}

/// "Pair now": pairs the phone on the cable even if Conduit would leave it alone.
pub fn pair_now() {
    let Some(me) = running().filter(|me| !me.ctx.state.with(StateData::is_paired)) else { return };
    me.policy.borrow_mut().user_asked();
    me.problem.set(None);
    me.evaluate_for(true);
}

/// The phone on the cable that is not paired because it was restarted and wants its PIN. The mirror may show it: it is
/// the only one, and it has the phone app (rule 2).
pub fn phone_behind_its_pin() -> Option<conduit_adb::Serial> {
    conduit_adb::Serial::parse(running()?.behind_pin.borrow().as_deref()?).ok()
}

/// Starts the watch afresh: every phone is asked once more whether it has the app, and adb is looked for again.
pub fn look_again(ctx: &Ctx) {
    session::locate_adb(ctx, || {
        let Some(me) = running().filter(|me| !me.busy.get() && !me.ctx.hub.has_client()) else { return };
        me.stop_watcher();
        me.evaluate();
    });
}

/// "Install on …": rule 2's exception, see [`first_steps::put_app`].
pub fn install_app() {
    let Some(me) = running().filter(|me| *me.install.borrow() != Work::Installing) else { return };
    let NewUsbPhone::NeedsApp { serial, .. } = me.news.borrow().clone() else { return };
    let Some(adb) = me.ctx.adb() else { return };
    me.set_install(Work::Installing);
    let done = Rc::clone(&me);
    let phone = serial.clone();
    let put = async move {
        match tokio::task::spawn_blocking(phone_app).await.ok().flatten() {
            Some(apk) => first_steps::put_app(&adb, &serial, &apk).await,
            None => Work::InstallFailed("This copy of Conduit came without the phone app.".into()),
        }
    };
    me.ctx.hub.spawn(put, move |came: Work| {
        log::info!("phone app {}", if came == Work::Installed { "installed" } else { "not installed" });
        let (is_there, waits) = (came == Work::Installed, matches!(came, Work::NeedsSwitch { .. }));
        done.set_install(came);
        if is_there {
            look_again(&done.ctx);
        } else if waits {
            done.wait_for_the_switch(phone);
        }
    });
}

impl AutoPair {
    fn say(&self, line: String) {
        self.summary.replace(Some(line));
        self.ctx.state.touch(Changes::SETTINGS);
    }

    fn set_install(&self, work: Work) {
        self.install.replace(work);
        self.ctx.state.touch(Changes::USB);
    }

    /// Still part of the click on "Install on …": goes on by itself once the phone's switch is on.
    fn wait_for_the_switch(self: &Rc<Self>, serial: String) {
        let Some(adb) = self.ctx.adb() else { return };
        // A later click, or another phone, has a wait of its own or none.
        let mine = self.waits_for_switch.get() + 1;
        self.waits_for_switch.set(mine);
        let me = Rc::clone(self);
        let wait = async move { first_steps::switched_on(&adb, &serial, Duration::from_secs(2), 300).await };
        self.ctx.hub.spawn(wait, move |on: bool| {
            let still = matches!(*me.install.borrow(), Work::NeedsSwitch { .. }) && me.waits_for_switch.get() == mine;
            match (still, on) {
                (true, true) => install_app(),
                (true, false) => me.set_install(Work::InstallFailed(first_steps::SWITCH_STAYED_OFF.into())),
                _ => {}
            }
        });
    }

    fn new_phone(&self, phone: NewUsbPhone) {
        let was = self.install.borrow().clone();
        // The watch starts afresh right after an install: that is no news.
        if *self.news.borrow() == phone || (phone == NewUsbPhone::Unknown && was == Work::Installed) {
            return;
        }
        if matches!(phone, NewUsbPhone::Ready | NewUsbPhone::Nothing) && was != Work::Installing {
            self.install.take();
        }
        self.news.replace(phone);
        self.ctx.state.touch(Changes::USB);
    }

    /// Why the phone on the cable is not being paired by itself; `None` while it is.
    fn waits(&self) -> Option<&'static str> {
        if self.busy.get() {
            return None;
        }
        self.problem.get().or_else(|| {
            let seen = self.seen.borrow();
            if self.policy.borrow().is_left_alone(seen.as_deref()?) {
                return Some("You unpaired this phone, so Conduit leaves it alone until you say so.");
            }
            (!self.ctx.settings.borrow().auto_pair_over_usb).then_some("Pairing by itself is off in Settings.")
        })
    }

    fn evaluate(self: &Rc<Self>) {
        self.evaluate_for(false);
    }

    /// `asked`: by the user, so it does not matter that pairing by itself is off.
    fn evaluate_for(self: &Rc<Self>, asked: bool) {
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
            enabled: asked || self.ctx.settings.borrow().auto_pair_over_usb,
            serial: serial.as_deref(),
            owner,
            paired,
            key_rejected,
            busy: busy || self.busy.get() || self.waits_for_pin.get(),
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
        self.problem.set(None);
        self.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Pairing);
        let me = Rc::clone(self);
        let on = serial.clone();
        self.ctx.hub.spawn(async move { pair_and_store(adb, on).await }, move |r| {
            me.busy.set(false);
            let mut why = None;
            let outcome = match r {
                Ok(new) => {
                    me.paired(new, &serial);
                    Outcome::Paired
                }
                Err(e) => {
                    me.ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
                    let outcome = Outcome::of(&e);
                    why = Some(reason(&e).map(str::to_owned));
                    log::info!("not paired over the cable: {outcome:?}");
                    if outcome == Outcome::Failed {
                        log::debug!("pairing over the cable: {}", error_text(&e));
                    }
                    outcome
                }
            };
            me.policy.borrow_mut().finished(outcome, &serial, Instant::now());
            // Before its first PIN Android hides the app, which then looks like one that is too old.
            if matches!(outcome, Outcome::Failed | Outcome::Unsupported) && !me.ctx.state.with(StateData::is_paired) {
                me.wait_for_pin(serial.clone());
            }
            if let Some(reason) = why {
                let tries_again = !me.policy.borrow().is_left_alone(&serial);
                me.problem.set(first_steps::pairing_problem(reason.as_deref(), tries_again));
            }
            me.evaluate();
        });
    }

    /// The phone did not pair. If it only waits for its PIN, Conduit pairs it as soon as that was typed.
    fn wait_for_pin(self: &Rc<Self>, serial: String) {
        let Some(adb) = self.ctx.adb() else { return };
        let me = Rc::clone(self);
        let ask = {
            let serial = serial.clone();
            async move { first_steps::waits_for_pin(&adb, &serial).await }
        };
        self.ctx.hub.spawn(ask, move |locked: Option<bool>| {
            if me.seen.borrow().as_ref() != Some(&serial) {
                return;
            }
            let waited = me.waits_for_pin.get();
            match locked {
                Some(false) if waited => {
                    log::info!("the phone was opened");
                    me.waits_for_pin.set(false);
                    me.policy.borrow_mut().user_asked();
                    me.problem.set(None);
                    me.ctx.state.touch(Changes::USB);
                    return me.evaluate();
                }
                None if waited => {}
                Some(true) if waited => {}
                Some(true) => {
                    me.waits_for_pin.set(true);
                    me.behind_pin.replace(Some(serial.clone()));
                    me.ctx.state.touch(Changes::USB);
                }
                _ => return,
            }
            let weak = Rc::downgrade(&me);
            glib::timeout_add_local_once(Duration::from_secs(2), move || {
                if let Some(me) = weak.upgrade() {
                    me.wait_for_pin(serial);
                }
            });
        });
    }

    fn forget_pin(&self) {
        self.waits_for_pin.set(false);
        self.behind_pin.take();
    }

    fn paired(self: &Rc<Self>, new: PairedSummary, serial: &str) {
        let (peer, name) = (new.peer_id.clone(), new.name.clone());
        let phone = if name.trim().is_empty() { "your phone".to_owned() } else { name };
        let (in_use, same) = session::after_auto_pairing(&self.ctx, new, serial.to_owned());
        if in_use {
            self.ctx.state.update(Changes::SESSION, |d| d.paired_at = Some(Instant::now()));
        }
        self.say(format!("Paired with {phone} over USB"));
        let (me, named, owner) = (Rc::downgrade(self), phone.clone(), peer.clone());
        if in_use {
            crate::ui::phone_ready::set_up_over(&self.ctx, serial);
        }
        crate::ui::settings::phone_setup::after_pairing(&self.ctx, serial, move |after, about| {
            let Some(me) = me.upgrade() else { return };
            crate::ui::phone_ready::set_up(&me.ctx, &owner, &after, about);
            // Unplugged meanwhile: nothing is known about the phone.
            if !after.is_empty() {
                let left = crate::ui::settings::phone_setup::refused(&after);
                me.say(setup_line(&named, left.as_deref()));
                session::refresh_phone_info(&me.ctx);
            }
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
                let feeds = [adb.subscribe(Arc::new(Feed(tx.clone()))), adb.subscribe_new_phone(Arc::new(Feed(tx)))];
                Some(Watcher { adb, feeds })
            },
            move |w| {
                me.watcher_starting.set(false);
                me.watcher.replace(w);
                me.evaluate(); // it may not be needed any more
            },
        );
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Some(seen) = rx.recv().await {
                let Some(me) = weak.upgrade() else { return };
                let p = match seen {
                    Seen::Phone(p) => p,
                    Seen::New(phone) => {
                        me.new_phone(phone);
                        continue;
                    }
                };
                if p.state == UsbPhoneState::Unknown || me.ctx.hub.has_client() {
                    continue;
                }
                let serial = p.serial.filter(|_| p.state == UsbPhoneState::Present);
                if *me.seen.borrow() != serial {
                    me.seen.replace(serial);
                    me.forget_pin();
                    me.problem.set(None);
                    me.evaluate();
                }
            }
        });
    }

    fn stop_watcher(&self) {
        let Some(w) = self.watcher.take() else { return };
        self.seen.take();
        self.forget_pin();
        w.feeds.iter().for_each(|f| f.cancel());
        self.new_phone(NewUsbPhone::Unknown);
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

    /// "Pair now" in the guide: after Unpair, and after Conduit gave up.
    #[test]
    fn the_users_own_click_ends_leaving_alone() {
        let mut b = Bench::new();
        assert!(!b.p.is_left_alone("PHONE1"));
        b.p.user_unpaired(Some("PHONE1".into()));
        assert_eq!(b.plug(0, Some("PHONE1")), None);
        assert!(b.p.is_left_alone("PHONE1"));
        b.p.user_asked();
        assert_eq!(b.plug(1, Some("PHONE1")), Some(Trigger::First));
        for at in [1, 10] {
            b.end(at, Outcome::Failed, "PHONE1");
            assert!(!b.p.is_left_alone("PHONE1"), "it tries again by itself");
            assert_eq!(b.plug(at + 25, Some("PHONE1")), Some(Trigger::First));
        }
        b.end(40, Outcome::Failed, "PHONE1");
        assert!(b.p.is_left_alone("PHONE1"), "gave up");
        assert_eq!(b.plug(1000, Some("PHONE1")), None);
        b.p.user_asked();
        assert_eq!(b.plug(1001, Some("PHONE1")), Some(Trigger::First));
        b.end(1002, Outcome::Paired, "PHONE1");
        assert!(!b.p.is_left_alone("PHONE1"), "paired is not left alone");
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
