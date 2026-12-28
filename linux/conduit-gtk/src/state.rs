//! Main-thread application state and its change notification.
//!
//! `AppState` is shared through `Rc` (GTK objects live on the main thread only). Every write goes
//! through [`AppState::update`] with a [`Changes`] mask; listeners run once per main-loop turn with
//! the merged mask, so a burst of tunnel events re-renders each view once. A listener may call
//! `update` again: the write is deferred to the next idle instead of tripping a `RefCell` borrow.
//!
//! The pure helpers at the bottom (problem text, labels, the telemetry reducer, LAN host checks)
//! port `TunnelModel.swift` / `TelemetryStore.swift` and are unit-tested without GTK.
//!
//! Privacy: nothing here logs. Media titles live in memory only for display.

use crate::design::icon::sym;
use conduit_platform::lan::InterfaceKind;
use conduit_platform::secrets::KeyringTrouble;
use conduit_ffi::{
    ActiveRoute, ConnState, ConnectionProblem, PermissionsState, PhoneLanStatus, SessionSnapshot,
    TelemetryInfo, TelemetryUpdate, TransportMode, UsbCable, UsbPhonePresence, UsbPhoneState,
};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Which parts of [`StateData`] changed. Combine with `|`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changes(u32);

impl Changes {
    pub const NONE: Changes = Changes(0);
    pub const SESSION: Changes = Changes(1);
    pub const USB: Changes = Changes(1 << 1);
    pub const TELEMETRY: Changes = Changes(1 << 2);
    pub const PAIRING: Changes = Changes(1 << 3);
    pub const LATENCY: Changes = Changes(1 << 4);
    pub const CAPS: Changes = Changes(1 << 5);
    pub const PHONE_INFO: Changes = Changes(1 << 6);
    pub const SETTINGS: Changes = Changes(1 << 7);
    pub const ERROR: Changes = Changes(1 << 8);
    /// The paired phones: which there are, their names, who is nearby.
    pub const PHONES: Changes = Changes(1 << 9);
    pub const ALL: Changes = Changes(u32::MAX);

    /// True when any flag of `other` is set (so `ch.contains(A | B)` means "A or B changed").
    pub fn contains(self, other: Changes) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Changes {
    type Output = Changes;
    fn bitor(self, rhs: Changes) -> Changes {
        Changes(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Changes {
    fn bitor_assign(&mut self, rhs: Changes) {
        self.0 |= rhs.0;
    }
}

/// Non-secret facts about the active phone (the session key never enters `AppState`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedSummary {
    pub peer_id: String,
    pub name: String,
    pub last_lan_host: Option<String>,
}

/// One paired phone as the switcher, the tray and the command bar show it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhoneInfo {
    pub peer_id: String,
    /// The user's name for it, else the phone's own; unique in the list.
    pub name: String,
    /// The phone's own name, when the user gave it another one.
    pub model: Option<String>,
    /// It advertises itself on this network right now.
    pub nearby: bool,
    /// Its proven USB serial is the one on the cable.
    pub on_cable: bool,
    pub last_seen_ms: Option<i64>,
    /// Last battery level and charging state seen since Conduit started (memory only).
    pub battery: Option<(u8, bool)>,
    /// Its key can't be read right now (see [`StateData::keyring`]).
    pub no_key: bool,
}

/// Where the secret store keeps the key, for the honest note in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretLocation {
    SecretService,
    File,
}

/// Which pairing flow is running, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingActivity {
    Idle,
    Pairing,
    Unpairing,
}

pub struct StateData {
    pub session: SessionSnapshot,
    /// What carries a link over the network: Wi-Fi, the phone's USB tethering or a cable.
    pub medium: InterfaceKind,
    /// The active phone was connected since it became the active one: it is being reached again,
    /// not for the first time.
    pub had_session: bool,
    /// When a phone was paired over the cable: see [`StateData::just_paired`].
    pub paired_at: Option<std::time::Instant>,
    pub transport_mode: TransportMode,
    /// Last known USB presence of the active phone; `Unknown` (adb restarting) never overwrites a
    /// known answer. Another phone on the cable counts as absent here: see `usb_cable`.
    pub usb: UsbPhonePresence,
    /// Whose phone is on the cable.
    pub usb_cable: UsbCable,
    /// Every paired phone, in the order they were paired (empty until the secret store answered).
    pub phones: Vec<PhoneInfo>,
    pub telemetry: Option<TelemetryInfo>,
    /// The tunnel dropped: the telemetry values shown are from the last session.
    pub telemetry_stale: bool,
    pub latency_ms: Option<u64>,
    /// `None` until the secret store answered; `Some(None)` means not paired.
    pub paired: Option<Option<PairedSummary>>,
    pub secret_location: Option<SecretLocation>,
    /// Why some paired phone's key can't be read. Never "not paired": `paired` then holds the
    /// phone, or an unnamed one when the keyring is locked and not even the names are known.
    pub keyring: Option<KeyringTrouble>,
    /// The keyring asks for its password right now, in a window of its own.
    pub keyring_asks: bool,
    pub pairing: PairingActivity,
    pub caps: Option<conduit_platform::caps::Capabilities>,
    pub permissions: Option<PermissionsState>,
    pub phone_lan: Option<PhoneLanStatus>,
    /// LAN hosts the tunnel dials, best first (what was pushed to the client).
    pub lan_hosts: Vec<String>,
    /// A client-side failure (secret store, client creation); never content.
    pub last_error: Option<String>,
    /// Whether the window hides to the tray on close.
    pub tray_active: bool,
    /// A freedesktop notification daemon answered.
    pub notifier_active: bool,
    pub client_alive: bool,
    /// "Ring phone" was sent from this computer and has not ended yet (optimistic: older
    /// companions never push `telemetry.ring`). Cleared on Stop, on the 30 s deadline, on a
    /// phone report that ringing stopped, and when the session drops.
    pub ring_local: bool,
}

impl Default for StateData {
    fn default() -> Self {
        Self {
            session: SessionSnapshot {
                state: ConnState::Disconnected,
                route: ActiveRoute::Disconnected,
                epoch: 0,
                peer: None,
                problem: None,
            },
            transport_mode: TransportMode::Auto,
            usb: UsbPhonePresence { state: UsbPhoneState::Unknown, serial: None },
            medium: InterfaceKind::Wifi,
            usb_cable: UsbCable::Unknown,
            phones: Vec::new(),
            had_session: false,
            paired_at: None,
            telemetry: None,
            telemetry_stale: false,
            latency_ms: None,
            paired: None,
            secret_location: None,
            keyring: None,
            keyring_asks: false,
            pairing: PairingActivity::Idle,
            caps: None,
            permissions: None,
            phone_lan: None,
            lan_hosts: Vec::new(),
            last_error: None,
            tray_active: false,
            notifier_active: false,
            client_alive: false,
            ring_local: false,
        }
    }
}

impl StateData {
    /// `USB`, `Wi-Fi`, `USB tether`, `Ethernet` or `Offline`.
    pub fn route_label(&self) -> &'static str {
        route_label(&self.session.route, self.medium)
    }

    /// What carries the encrypted link, for "Encrypted … scrcpy". Without one, what it mostly is.
    pub fn link_name(&self) -> &'static str {
        match self.session.route {
            ActiveRoute::Disconnected => InterfaceKind::Wifi.label(),
            _ => self.route_label(),
        }
    }

    /// The same where no cable to the phone is meant: "Wi-Fi" or "Ethernet".
    pub fn air_name(&self) -> &'static str {
        match self.link_name() {
            "USB" => InterfaceKind::Wifi.label(),
            name => name,
        }
    }

    /// `USB · 3 ms` while active, else `None`.
    pub fn route_badge(&self) -> Option<String> {
        if !self.is_active() || self.session.route == ActiveRoute::Disconnected {
            return None;
        }
        let name = self.route_label();
        Some(match self.latency_ms {
            Some(ms) => format!("{name} · {ms} ms"),
            None => name.to_owned(),
        })
    }

    /// The symbol that goes with [`Self::route_label`].
    pub fn route_symbol(&self) -> &'static str {
        match (&self.session.route, self.medium) {
            (ActiveRoute::Usb, _) | (_, InterfaceKind::UsbTether) => sym::USB,
            (_, InterfaceKind::Wifi) => sym::WIFI,
            _ => sym::LAN,
        }
    }

    pub fn is_active(&self) -> bool {
        self.session.state == ConnState::Active
    }

    pub fn is_paired(&self) -> bool {
        matches!(self.paired, Some(Some(_)))
    }

    pub fn paired_summary(&self) -> Option<&PairedSummary> {
        self.paired.as_ref().and_then(|p| p.as_ref())
    }

    pub fn active_phone(&self) -> Option<&PhoneInfo> {
        let peer = &self.paired_summary()?.peer_id;
        self.phones.iter().find(|p| p.peer_id == *peer)
    }

    /// The paired phones other than the active one.
    pub fn other_phones(&self) -> impl Iterator<Item = &PhoneInfo> {
        let active = self.paired_summary().map(|p| p.peer_id.as_str());
        self.phones.iter().filter(move |p| Some(p.peer_id.as_str()) != active)
    }

    /// The phone's name for headings: the one in the list of phones (the user's own name for
    /// it), else the model from `sys.hello`, else the paired name.
    pub fn phone_name(&self) -> String {
        if let Some(p) = self.active_phone() {
            return p.name.clone();
        }
        if let Some(peer) = &self.session.peer {
            if !peer.device_model.trim().is_empty() {
                return peer.device_model.clone();
            }
        }
        self.paired_summary().map(|p| p.name.clone()).unwrap_or_else(|| "No phone paired".to_owned())
    }

    /// Whether the phone is ringing: rung from here and not yet stopped, or reported ringing by
    /// live telemetry. Only while the session is active.
    pub fn is_ringing(&self) -> bool {
        self.is_active()
            && (self.ring_local
                || (!self.telemetry_stale && self.telemetry.as_ref().is_some_and(|t| t.is_ringing_phone)))
    }

    /// The USB serial the adb watcher reported for the paired phone, if attached.
    pub fn usb_serial(&self) -> Option<&str> {
        match self.usb.state {
            UsbPhoneState::Present => self.usb.serial.as_deref(),
            _ => None,
        }
    }

    /// Why the cable does not help the active phone, when that is not obvious: another phone is
    /// on it, or several are.
    pub fn cable_note(&self) -> Option<String> {
        match &self.usb_cable {
            UsbCable::Several(2) => Some("Two phones are plugged in: unplug one or use Wi-Fi.".to_owned()),
            UsbCable::Several(n) => Some(format!("{n} phones are plugged in: leave one or use Wi-Fi.")),
            UsbCable::Other(_) => Some(match self.other_phones().find(|p| p.on_cable) {
                Some(p) => format!("{} is on the USB cable, not {}.", p.name, self.phone_name()),
                None => format!("Another phone is on the USB cable, not {}.", self.phone_name()),
            }),
            UsbCable::Refused(_) if self.phones.len() > 1 => {
                Some(format!("The phone on the USB cable is not {}.", self.phone_name()))
            }
            _ => None,
        }
    }

    /// A keyring that is installed counts only when the keys are in it.
    pub fn settle_keyring(&mut self) {
        if let (Some(caps), Some(at)) = (&mut self.caps, self.secret_location) {
            caps.secret_service = at == SecretLocation::SecretService;
        }
    }

    /// Why the active phone can't be connected although it is paired: its key is out of reach.
    pub fn needs_keyring(&self) -> Option<&KeyringTrouble> {
        let blocked = !self.client_alive && self.is_paired() && self.active_phone().is_none_or(|p| p.no_key);
        self.keyring.as_ref().filter(|_| blocked)
    }

    /// Paired over the cable a moment ago. The phone opens its door anew for the new key, and arming Wireless scrcpy
    /// restarts its adb: a link that breaks off in that moment is no fault anybody has to hear about.
    pub fn just_paired(&self) -> bool {
        self.paired_at.is_some_and(|t| t.elapsed() < OPENS_ITS_DOOR)
    }

    /// The one step that helps while no phone is connected. Pairing with a QR code leads only when
    /// no phone is paired; a paired phone that is away never needs it.
    pub fn next_step(&self) -> NextStep {
        if self.is_active() || self.paired.is_none() {
            return NextStep::Wait;
        }
        if !self.is_paired() {
            return NextStep::Pair;
        }
        let problem = self.session.problem.as_ref();
        if self.needs_keyring().is_none() && self.key_refused() && self.cable_note().is_none() {
            return NextStep::PairAgain;
        }
        if !self.client_alive || self.session.state == ConnState::Disconnected {
            if self.just_paired() {
                return NextStep::Wait;
            }
            return NextStep::Connect;
        }
        match problem {
            // Only the phone can end these (or a pause ends by itself); Conduit sees it soon.
            None | Some(ConnectionProblem::PausedOnPhone | ConnectionProblem::TurnedOffOnPhone) => NextStep::Wait,
            Some(_) => NextStep::TryNow,
        }
    }

    /// The phone in use refused the key. With several phones the "no" can come from another one, at an address
    /// this one had or might have (a hotspot, the way out to the internet), while this one just isn't there.
    fn key_refused(&self) -> bool {
        self.session.problem == Some(ConnectionProblem::AuthRejected) && self.phones.len() < 2
    }

    /// The state in a word or two while the paired phone is known not to take the connection.
    pub fn problem_label(&self) -> Option<&'static str> {
        if self.is_active() || !self.is_paired() || !self.client_alive {
            return None;
        }
        match self.session.problem.as_ref()? {
            ConnectionProblem::PausedOnPhone => Some("Paused on phone"),
            ConnectionProblem::TurnedOffOnPhone => Some("Off on phone"),
            ConnectionProblem::ConnectionRefused | ConnectionProblem::PhoneUnreachable => Some("Not answering"),
            ConnectionProblem::AuthRejected if self.key_refused() => Some("Pair again"),
            ConnectionProblem::AuthRejected => Some("Not answering"),
            _ => None,
        }
    }

    /// The label of the button that starts the connection.
    pub fn connect_label(&self) -> &'static str {
        if self.needs_keyring().is_some() { "Try again" } else { "Connect" }
    }

    /// The honest explanation of the last failure, or `None` while active / without a problem.
    pub fn problem_text(&self) -> Option<String> {
        if self.is_active() {
            return None;
        }
        if let Some(t) = self.needs_keyring() {
            return Some(describe_keyring(t));
        }
        // A phone that said no explains more than the cable does.
        let refused = matches!(self.usb_cable, UsbCable::Refused(_));
        if refused || self.session.problem.as_ref() != Some(&ConnectionProblem::AuthRejected) {
            if let Some(note) = self.cable_note().filter(|_| self.session.problem.is_some()) {
                return Some(note);
            }
        }
        if self.session.problem == Some(ConnectionProblem::AuthRejected) && !self.key_refused() {
            return Some(
                "This phone isn't answering. Open Conduit on it and keep both on the same Wi-Fi. If it was reset or \
                 paired elsewhere, pair it again."
                    .into(),
            );
        }
        self.session.problem.as_ref().map(|p| describe_problem(p, self.transport_mode, &self.lan_hosts))
    }
}

/// What helps while no phone is connected ([`StateData::next_step`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NextStep {
    /// Nothing to press: connected, starting, looking for the phone, or it is up to the phone.
    Wait,
    /// No phone is paired.
    Pair,
    /// The phone refused this computer's key.
    PairAgain,
    /// Stopped: Connect starts it again.
    Connect,
    /// Trying by itself; pressing ends the wait before the next try.
    TryNow,
}

fn describe_keyring(t: &KeyringTrouble) -> String {
    match t {
        KeyringTrouble::Away => "The keyring that holds this phone's key isn't running. Start it (GNOME Keyring, KWallet \
                                 or KeePassXC) and Conduit goes on by itself."
            .to_owned(),
        KeyringTrouble::Locked { .. } => {
            "The keyring that holds this phone's key is locked. Unlock it, or press Try again to be asked for its password."
                .to_owned()
        }
        KeyringTrouble::NoKey => "The keyring doesn't show this phone's key. If its database is locked, unlock it and \
                                  Conduit goes on by itself. If the key was deleted, unpair the phone and pair it again."
            .to_owned(),
        KeyringTrouble::Failed(e) => format!("The keyring didn't give this phone's key ({e})."),
    }
}

type Listener = Rc<dyn Fn(&StateData, Changes)>;

/// Shared main-thread state with coalesced change notification.
pub struct AppState {
    data: RefCell<StateData>,
    listeners: RefCell<Vec<(u64, Listener)>>,
    next_id: Cell<u64>,
    pending: Cell<Changes>,
    scheduled: Cell<bool>,
}

/// Returned by [`AppState::listen`]; pass to [`AppState::unlisten`] when a view goes away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListenerId(u64);

impl AppState {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            data: RefCell::new(StateData::default()),
            listeners: RefCell::new(Vec::new()),
            next_id: Cell::new(1),
            pending: Cell::new(Changes::NONE),
            scheduled: Cell::new(false),
        })
    }

    /// Reads the state. Do not call `update` from inside `f` (it would be deferred anyway).
    pub fn with<R>(&self, f: impl FnOnce(&StateData) -> R) -> R {
        f(&self.data.borrow())
    }

    /// Applies `f` and schedules listeners for `changes`. Safe to call from a listener.
    pub fn update(self: &Rc<Self>, changes: Changes, f: impl FnOnce(&mut StateData) + 'static) {
        match self.data.try_borrow_mut() {
            Ok(mut d) => {
                f(&mut d);
                drop(d);
                self.mark(changes);
            }
            Err(_) => {
                let this = Rc::clone(self);
                glib::idle_add_local_once(move || this.update(changes, f));
            }
        }
    }

    /// Schedules listeners without changing data (e.g. after a settings edit).
    pub fn touch(self: &Rc<Self>, changes: Changes) {
        self.mark(changes);
    }

    /// Registers `f`; it runs at once with `Changes::ALL` so a new view renders its first frame.
    pub fn listen(self: &Rc<Self>, f: impl Fn(&StateData, Changes) + 'static) -> ListenerId {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let f: Listener = Rc::new(f);
        if let Ok(d) = self.data.try_borrow() {
            f(&d, Changes::ALL);
        } else {
            self.mark(Changes::ALL);
        }
        self.listeners.borrow_mut().push((id, f));
        ListenerId(id)
    }

    pub fn unlisten(&self, id: ListenerId) {
        self.listeners.borrow_mut().retain(|(i, _)| *i != id.0);
    }

    fn mark(self: &Rc<Self>, changes: Changes) {
        if changes.is_empty() {
            return;
        }
        self.pending.set(self.pending.get() | changes);
        if self.scheduled.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        glib::idle_add_local_once(move || this.flush());
    }

    fn flush(self: &Rc<Self>) {
        self.scheduled.set(false);
        let changes = self.pending.replace(Changes::NONE);
        if changes.is_empty() {
            return;
        }
        let listeners: Vec<Listener> = self.listeners.borrow().iter().map(|(_, f)| Rc::clone(f)).collect();
        for f in listeners {
            match self.data.try_borrow() {
                Ok(d) => f(&d, changes),
                Err(_) => {
                    // Mid-write (cannot happen on one thread outside `update`); retry next turn.
                    self.mark(changes);
                    return;
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Pure helpers (unit-tested).
// ---------------------------------------------------------------------------------------------

/// How long the link may break off after a pairing over the cable (measured: 4 s on a POCO M3, and 4 s more while
/// Wireless scrcpy is armed).
const OPENS_ITS_DOOR: std::time::Duration = std::time::Duration::from_secs(12);

/// Applies one session snapshot (R-02): the route only counts while active.
pub fn apply_session(d: &mut StateData, snapshot: SessionSnapshot) {
    let active = snapshot.state == ConnState::Active;
    use ConnectionProblem as P;
    let said_by_phone = matches!(snapshot.problem, Some(P::PausedOnPhone | P::TurnedOffOnPhone | P::AuthRejected));
    let opening = d.just_paired() && !said_by_phone;
    d.session = SessionSnapshot {
        route: if active { snapshot.route } else { ActiveRoute::Disconnected },
        problem: if active || opening { None } else { snapshot.problem },
        ..snapshot
    };
    d.had_session |= active;
    if !active {
        d.latency_ms = None;
        d.ring_local = false;
    }
}

/// Applies USB presence; `Unknown` keeps the last answer (adb restarting must not flap features).
/// Returns true when attachment changed.
pub fn apply_usb(d: &mut StateData, presence: UsbPhonePresence) -> bool {
    if presence.state == UsbPhoneState::Unknown && d.usb.state != UsbPhoneState::Unknown {
        return false;
    }
    let was = d.usb.state == UsbPhoneState::Present;
    d.usb = presence;
    was != (d.usb.state == UsbPhoneState::Present)
}

/// Applies whose phone is on the cable; returns true when the active phone was attached or
/// detached. With several paired phones a phone counts only once a session proved it is the
/// active one; with a single one an unproven phone counts as before, unless it said no.
pub fn apply_usb_cable(d: &mut StateData, cable: UsbCable) -> bool {
    let presence = match &cable {
        UsbCable::Mine(s) => UsbPhonePresence { state: UsbPhoneState::Present, serial: Some(s.clone()) },
        UsbCable::Unproven(s) if d.phones.len() < 2 => {
            UsbPhonePresence { state: UsbPhoneState::Present, serial: Some(s.clone()) }
        }
        UsbCable::Unknown => UsbPhonePresence { state: UsbPhoneState::Unknown, serial: None },
        _ => UsbPhonePresence { state: UsbPhoneState::Absent, serial: None },
    };
    if cable != UsbCable::Unknown {
        d.usb_cable = cable;
    }
    apply_usb(d, presence)
}

/// `Connected · USB · 3 ms`, `Nearby`, `Last seen 2 h ago`: one phone's line in the switcher.
pub fn phone_line(d: &StateData, p: &PhoneInfo, now_ms: i64) -> String {
    if d.active_phone().is_some_and(|a| a.peer_id == p.peer_id) {
        if let Some(badge) = d.route_badge() {
            return format!("Connected · {badge}");
        }
        if d.client_alive && d.session.state != ConnState::Disconnected {
            if let Some(label) = d.problem_label() {
                return label.to_owned();
            }
            if d.had_session {
                return "Reconnecting…".to_owned();
            }
            return if p.nearby || p.on_cable { "Connecting…" } else { "Looking for it…" }.to_owned();
        }
        return "Not connected".to_owned();
    }
    if p.on_cable {
        "On the USB cable".to_owned()
    } else if p.nearby {
        "Nearby".to_owned()
    } else {
        match p.last_seen_ms {
            Some(t) => format!("Last seen {}", ago(now_ms.saturating_sub(t))),
            None => "Not nearby".to_owned(),
        }
    }
}

/// `just now`, `5 min ago`, `3 h ago`, `1 day ago`, `12 days ago`.
pub fn ago(ms: i64) -> String {
    let min = ms.max(0) / 60_000;
    match min {
        0 => "just now".to_owned(),
        1..60 => format!("{min} min ago"),
        60..1440 => format!("{} h ago", min / 60),
        1440..2880 => "1 day ago".to_owned(),
        _ => format!("{} days ago", min / 1440),
    }
}

/// An empty telemetry view (no media, no call, not ringing) that a battery push fills in.
pub fn empty_telemetry() -> TelemetryInfo {
    use conduit_ffi::{BatteryInfo, CallInfo, CallPhase, ChargeSource, MediaInfo};
    TelemetryInfo {
        battery: BatteryInfo { level_pct: 0, is_charging: false, charge_source: ChargeSource::None, temp_tenths_c: 0 },
        media: MediaInfo {
            available: false,
            package: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            is_playing: false,
            can_next: false,
            can_prev: false,
            artwork_jpeg: None,
        },
        call: CallInfo {
            supported: false,
            permission_granted: false,
            enabled: false,
            can_control: false,
            phase: CallPhase::Idle,
            is_incoming: false,
            since_ms: 0,
        },
        is_ringing_phone: false,
    }
}

/// Folds a telemetry update into the cached snapshot (`TelemetryStore.swift`). A battery push
/// before any snapshot starts from [`empty_telemetry`] (the snapshot fetch can fail while pushes
/// still flow, and macOS shows each battery push on its own); other partial pushes wait for a
/// snapshot, since an empty view would show a made-up 0 % battery.
pub fn apply_telemetry(current: &mut Option<TelemetryInfo>, stale: &mut bool, update: TelemetryUpdate) {
    if matches!(update, TelemetryUpdate::Battery { .. }) && current.is_none() {
        *current = Some(empty_telemetry());
        *stale = false;
    }
    match update {
        TelemetryUpdate::Snapshot { snapshot } => {
            *current = Some(snapshot);
            *stale = false;
        }
        TelemetryUpdate::Battery { battery } => {
            if let Some(t) = current {
                t.battery = battery;
                *stale = false;
            }
        }
        TelemetryUpdate::Media { media } => {
            if let Some(t) = current {
                // Keep the artwork across updates that do not carry it for the same track.
                let keep_art = media.artwork_jpeg.is_none()
                    && t.media.title == media.title
                    && t.media.artist == media.artist
                    && t.media.package == media.package;
                let art = if keep_art { t.media.artwork_jpeg.take() } else { None };
                t.media = media;
                if keep_art {
                    t.media.artwork_jpeg = art;
                }
            }
        }
        TelemetryUpdate::Call { call } => {
            if let Some(t) = current {
                t.call = call;
            }
        }
        TelemetryUpdate::Ring { is_ringing } => {
            if let Some(t) = current {
                t.is_ringing_phone = is_ringing;
            }
        }
        // The player's own buttons, position and volume: Home doesn't show them yet.
        TelemetryUpdate::Theme { .. } | TelemetryUpdate::Player { .. } => {}
        TelemetryUpdate::Offline => *stale = true,
    }
}

/// Short connection state label.
pub fn state_label(s: ConnState) -> &'static str {
    match s {
        ConnState::Disconnected => "Disconnected",
        ConnState::EnsuringForward => "Setting up ADB…",
        ConnState::StartingService => "Starting service…",
        ConnState::Connecting => "Connecting…",
        ConnState::Handshaking => "Authenticating…",
        ConnState::Active => "Connected",
        ConnState::Reconnecting => "Reconnecting…",
    }
}

fn route_label(route: &ActiveRoute, medium: InterfaceKind) -> &'static str {
    match (route, medium) {
        (ActiveRoute::Usb, _) => "USB",
        (ActiveRoute::Disconnected, _) => "Offline",
        (_, InterfaceKind::Bridge) => InterfaceKind::Ethernet.label(),
        (_, m) => m.label(),
    }
}

/// Plain-language reason for a failed connection (`TunnelModel.describe`, Linux wording).
pub fn describe_problem(p: &ConnectionProblem, mode: TransportMode, lan_hosts: &[String]) -> String {
    match p {
        ConnectionProblem::LocalNetworkBlocked => {
            let list = if lan_hosts.is_empty() { "none".to_owned() } else { lan_hosts.join(", ") };
            format!(
                "The phone's address ({list}) can't be reached from this network. Join the phone's hotspot or \
                 Wi-Fi, check a firewall isn't blocking port 27777, or plug in USB."
            )
        }
        ConnectionProblem::NoLanAddress => "Looking for your phone. Open Conduit on it on the same Wi-Fi or hotspot, or \
             plug in USB. No QR code needed."
            .to_owned(),
        ConnectionProblem::PhoneUnreachable => "Your phone isn't answering. Open Conduit on it and keep both on the \
             same Wi-Fi; it connects by itself. No QR code needed."
            .to_owned(),
        ConnectionProblem::ConnectionRefused => "Conduit isn't running on the phone. Open it there, with Wireless Mode \
             on, and it connects by itself. No QR code needed."
            .to_owned(),
        ConnectionProblem::AuthRejected => "Your phone rejected this computer's key. Pair again via QR.".to_owned(),
        ConnectionProblem::PausedOnPhone => "Disconnected on the phone. It usually reconnects by itself within 10 \
             minutes; to connect now, tap Reconnect in Conduit on the phone. No QR code needed."
            .to_owned(),
        ConnectionProblem::TurnedOffOnPhone => "Conduit is turned off on the phone. Turn it on in the Conduit app \
             on the phone and it reconnects by itself. No QR code needed."
            .to_owned(),
        ConnectionProblem::UsbUnavailable => match mode {
            TransportMode::UsbOnly => "No phone on USB. Plug it in (and allow USB debugging), or switch Connection \
                 Mode to Auto."
                .to_owned(),
            _ => "Looking for your phone. Plug in USB, or open Conduit on it on the same Wi-Fi. No QR code needed.".to_owned(),
        },
        ConnectionProblem::Other { message } => {
            log_once(message);
            "The connection to your phone broke off. Conduit tries again by itself. No QR code needed.".to_owned()
        }
    }
}

/// The text is asked for on every redraw, and a retry comes every few seconds: the log gets it once.
fn log_once(message: &str) {
    thread_local!(static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });
    LAST.with_borrow_mut(|last| {
        if last != message {
            log::info!("connection problem: {message}");
            message.clone_into(last);
        }
    });
}

/// `82% · Charging (USB) · 31.4 °C`.
pub fn battery_line(b: &conduit_ffi::BatteryInfo) -> String {
    let mut s = format!("{}%", b.level_pct);
    if b.is_charging {
        let src = match b.charge_source {
            conduit_ffi::ChargeSource::Ac => " (AC)",
            conduit_ffi::ChargeSource::Usb => " (USB)",
            conduit_ffi::ChargeSource::Wireless => " (wireless)",
            conduit_ffi::ChargeSource::None => "",
        };
        s.push_str(&format!(" · Charging{src}"));
    }
    if b.temp_tenths_c != 0 {
        s.push_str(&format!(" · {:.1} °C", f64::from(b.temp_tenths_c) / 10.0));
    }
    s
}

/// True for a host the tunnel may dial: a private / link-local IP literal, never loopback.
pub fn is_dialable_lan_host(host: &str) -> bool {
    match host.trim().parse::<std::net::IpAddr>() {
        Ok(ip) => !ip.is_loopback() && conduit_protocol::is_allowed_lan_ip(ip),
        Err(_) => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use conduit_ffi::{BatteryInfo, CallInfo, CallPhase, ChargeSource, MediaInfo, PeerInfo};

    pub(crate) fn telemetry() -> TelemetryInfo {
        TelemetryInfo {
            battery: BatteryInfo { level_pct: 50, is_charging: false, charge_source: ChargeSource::None, temp_tenths_c: 0 },
            media: MediaInfo {
                available: true,
                package: "p".into(),
                title: "t".into(),
                artist: "a".into(),
                album: String::new(),
                is_playing: true,
                can_next: true,
                can_prev: true,
                artwork_jpeg: Some(vec![1, 2, 3]),
            },
            call: CallInfo {
                supported: true,
                permission_granted: true,
                enabled: true,
                can_control: false,
                phase: CallPhase::Idle,
                is_incoming: false,
                since_ms: 0,
            },
            is_ringing_phone: false,
        }
    }

    #[test]
    fn changes_combine() {
        let c = Changes::SESSION | Changes::USB;
        assert!(c.contains(Changes::USB) && c.contains(Changes::SESSION));
        assert!(!c.contains(Changes::TELEMETRY));
        assert!(Changes::NONE.is_empty());
        assert!(Changes::ALL.contains(Changes::ERROR));
    }

    #[test]
    fn session_route_and_problem_only_count_when_relevant() {
        let mut d = StateData { latency_ms: Some(4), ..Default::default() };
        apply_session(
            &mut d,
            SessionSnapshot {
                state: ConnState::Reconnecting,
                route: ActiveRoute::Usb,
                epoch: 2,
                peer: None,
                problem: Some(ConnectionProblem::AuthRejected),
            },
        );
        assert_eq!(d.session.route, ActiveRoute::Disconnected);
        assert_eq!(d.latency_ms, None);
        assert!(d.problem_text().unwrap_or_default().contains("Pair again"));
        apply_session(
            &mut d,
            SessionSnapshot {
                state: ConnState::Active,
                route: ActiveRoute::Usb,
                epoch: 3,
                peer: Some(PeerInfo { protocol_version: 3, sdk_int: 36, app_version: "1".into(), device_model: "V2437".into() }),
                problem: Some(ConnectionProblem::PhoneUnreachable),
            },
        );
        assert_eq!(d.session.route, ActiveRoute::Usb);
        assert!(d.session.problem.is_none());
        assert_eq!(d.problem_text(), None);
        assert_eq!(d.phone_name(), "V2437");
    }

    #[test]
    fn usb_unknown_keeps_last_answer() {
        let mut d = StateData::default();
        assert!(apply_usb(&mut d, UsbPhonePresence { state: UsbPhoneState::Present, serial: Some("ABC".into()) }));
        assert_eq!(d.usb_serial(), Some("ABC"));
        assert!(!apply_usb(&mut d, UsbPhonePresence { state: UsbPhoneState::Unknown, serial: None }));
        assert_eq!(d.usb_serial(), Some("ABC"));
        assert!(apply_usb(&mut d, UsbPhonePresence { state: UsbPhoneState::Absent, serial: None }));
        assert_eq!(d.usb_serial(), None);
    }

    fn two_phones() -> StateData {
        let phone = |id: &str, name: &str| PhoneInfo { peer_id: id.into(), name: name.into(), ..Default::default() };
        StateData {
            paired: Some(Some(PairedSummary { peer_id: "a".into(), name: "V2437".into(), last_lan_host: None })),
            phones: vec![phone("a", "Mine"), phone("b", "Work")],
            ..Default::default()
        }
    }

    #[test]
    fn another_phones_cable_is_not_this_phones() {
        let mut d = two_phones();
        assert_eq!(d.phone_name(), "Mine");
        // Nothing proves whose phone this is: no adb feature may use it yet.
        assert!(!apply_usb_cable(&mut d, UsbCable::Unproven("S".into())));
        assert_eq!(d.usb_serial(), None);
        assert!(apply_usb_cable(&mut d, UsbCable::Mine("S".into())));
        assert_eq!(d.usb_serial(), Some("S"));
        assert!(!apply_usb_cable(&mut d, UsbCable::Unknown), "adb restarting");
        assert_eq!(d.usb_serial(), Some("S"));
        for other in [UsbCable::Other("T".into()), UsbCable::Refused("T".into()), UsbCable::Several(2)] {
            apply_usb_cable(&mut d, other);
            assert_eq!(d.usb_serial(), None);
            assert!(d.cable_note().is_some());
        }
        assert_eq!(d.cable_note().as_deref(), Some("Two phones are plugged in: unplug one or use Wi-Fi."));
        d.phones[1].on_cable = true;
        apply_usb_cable(&mut d, UsbCable::Other("T".into()));
        assert_eq!(d.cable_note().as_deref(), Some("Work is on the USB cable, not Mine."));
        // One paired phone: as before, until it says no.
        d.phones.pop();
        apply_usb_cable(&mut d, UsbCable::Unproven("S".into()));
        assert_eq!(d.usb_serial(), Some("S"));
        apply_usb_cable(&mut d, UsbCable::Refused("S".into()));
        assert_eq!(d.usb_serial(), None);
    }

    #[test]
    fn phone_lines_say_what_is_known() {
        let mut d = two_phones();
        const HOUR: i64 = 3_600_000;
        assert_eq!(phone_line(&d, &d.phones[0], 0), "Not connected");
        d.client_alive = true;
        d.session.state = ConnState::Connecting;
        assert_eq!(phone_line(&d, &d.phones[0], 0), "Looking for it…");
        d.phones[0].nearby = true;
        assert_eq!(phone_line(&d, &d.phones[0], 0), "Connecting…");
        d.session.state = ConnState::Active;
        d.session.route = ActiveRoute::Usb;
        d.latency_ms = Some(3);
        assert_eq!(phone_line(&d, &d.phones[0], 0), "Connected · USB · 3 ms");
        assert_eq!(phone_line(&d, &d.phones[1], 0), "Not nearby");
        d.session.state = ConnState::Handshaking;
        d.had_session = true;
        assert_eq!(phone_line(&d, &d.phones[0], 0), "Reconnecting…");
        d.session.state = ConnState::Active;
        d.phones[1].last_seen_ms = Some(HOUR);
        assert_eq!(phone_line(&d, &d.phones[1], 3 * HOUR), "Last seen 2 h ago");
        assert_eq!(phone_line(&d, &d.phones[1], 30 * HOUR), "Last seen 1 day ago");
        d.phones[1].nearby = true;
        assert_eq!(phone_line(&d, &d.phones[1], 3 * HOUR), "Nearby");
        assert_eq!(d.other_phones().count(), 1);
    }

    #[test]
    fn telemetry_reducer_keeps_artwork_for_same_track_and_marks_stale() {
        let mut cur = None;
        let mut stale = false;
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Ring { is_ringing: true });
        assert!(cur.is_none(), "ring and media pushes need a snapshot first");
        let b = BatteryInfo { level_pct: 77, is_charging: true, charge_source: ChargeSource::Ac, temp_tenths_c: 0 };
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Battery { battery: b });
        assert_eq!(cur.as_ref().map(|t| t.battery), Some(b), "a battery push alone is shown");
        assert!(cur.as_ref().is_some_and(|t| !t.media.available && !t.is_ringing_phone));
        cur = None;
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Snapshot { snapshot: telemetry() });
        let mut m = telemetry().media;
        m.artwork_jpeg = None;
        m.is_playing = false;
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Media { media: m.clone() });
        let t = cur.as_ref().map(|t| (t.media.is_playing, t.media.artwork_jpeg.clone()));
        assert_eq!(t, Some((false, Some(vec![1, 2, 3]))));
        m.title = "other".into();
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Media { media: m });
        assert_eq!(cur.as_ref().and_then(|t| t.media.artwork_jpeg.clone()), None);
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Offline);
        assert!(stale);
        apply_telemetry(&mut cur, &mut stale, TelemetryUpdate::Snapshot { snapshot: telemetry() });
        assert!(!stale);
    }

    #[test]
    fn ringing_is_local_or_reported_and_only_while_active() {
        let mut d = StateData { ring_local: true, ..Default::default() };
        assert!(!d.is_ringing(), "never while disconnected");
        d.session.state = ConnState::Active;
        assert!(d.is_ringing());
        d.ring_local = false;
        assert!(!d.is_ringing());
        let mut t = telemetry();
        t.is_ringing_phone = true;
        d.telemetry = Some(t);
        assert!(d.is_ringing(), "the phone's own report counts");
        d.telemetry_stale = true;
        assert!(!d.is_ringing(), "a stale report does not");
        d.ring_local = true;
        apply_session(
            &mut d,
            SessionSnapshot { state: ConnState::Reconnecting, route: ActiveRoute::Usb, epoch: 1, peer: None, problem: None },
        );
        assert!(!d.ring_local, "a dropped session ends the local ring");
    }

    #[test]
    fn labels_and_badges() {
        let at = |state, route, medium, latency_ms| {
            let mut d = StateData { medium, latency_ms, ..Default::default() };
            (d.session.state, d.session.route) = (state, route);
            d
        };
        let lan = || ActiveRoute::Wifi { host: "10.0.0.2".into(), port: 27777 };
        let d = at(ConnState::Active, ActiveRoute::Usb, InterfaceKind::Wifi, Some(3));
        assert_eq!((d.route_badge().as_deref(), d.route_symbol()), (Some("USB · 3 ms"), sym::USB));
        let d = at(ConnState::Active, lan(), InterfaceKind::Wifi, None);
        assert_eq!((d.route_badge().as_deref(), d.route_symbol()), (Some("Wi-Fi"), sym::WIFI));
        let d = at(ConnState::Active, lan(), InterfaceKind::UsbTether, Some(1));
        assert_eq!((d.route_badge().as_deref(), d.route_symbol()), (Some("USB tether · 1 ms"), sym::USB));
        let d = at(ConnState::Active, lan(), InterfaceKind::Bridge, None);
        assert_eq!((d.route_badge().as_deref(), d.route_symbol()), (Some("Ethernet"), sym::LAN));
        assert_eq!(at(ConnState::Connecting, ActiveRoute::Usb, InterfaceKind::Wifi, Some(3)).route_badge(), None);
        assert_eq!(state_label(ConnState::Active), "Connected");
    }

    #[test]
    fn a_missing_keyring_is_not_an_unpaired_phone() {
        let phone = |id: &str, no_key| PhoneInfo { peer_id: id.into(), name: id.into(), no_key, ..Default::default() };
        let mut d = StateData {
            paired: Some(Some(PairedSummary { peer_id: "a".into(), name: "A".into(), last_lan_host: None })),
            phones: vec![phone("a", true), phone("b", false)],
            keyring: Some(KeyringTrouble::Away),
            ..Default::default()
        };
        assert!(d.problem_text().unwrap_or_default().contains("isn't running"));
        assert_eq!(d.connect_label(), "Try again");
        // The other phone's key is there: nothing to complain about.
        d.paired = Some(Some(PairedSummary { peer_id: "b".into(), name: "B".into(), last_lan_host: None }));
        assert_eq!((d.problem_text(), d.connect_label()), (None, "Connect"));
        // Locked, and no phone is known by name yet.
        d.phones.clear();
        d.keyring = Some(KeyringTrouble::Locked { dismissed: true });
        assert!(d.is_paired() && d.problem_text().unwrap_or_default().contains("locked"));
        d.client_alive = true;
        assert_eq!(d.problem_text(), None);
    }

    #[test]
    fn problem_texts_are_specific() {
        let usb_only = describe_problem(&ConnectionProblem::UsbUnavailable, TransportMode::UsbOnly, &[]);
        assert!(usb_only.contains("switch Connection Mode"));
        let auto = describe_problem(&ConnectionProblem::UsbUnavailable, TransportMode::Auto, &[]);
        assert!(auto.contains("Plug in USB"));
        let blocked =
            describe_problem(&ConnectionProblem::LocalNetworkBlocked, TransportMode::Auto, &["192.168.1.9".into()]);
        assert!(blocked.contains("192.168.1.9"));
        assert!(describe_problem(&ConnectionProblem::PausedOnPhone, TransportMode::Auto, &[]).contains("Reconnect"));
        assert!(describe_problem(&ConnectionProblem::TurnedOffOnPhone, TransportMode::Auto, &[]).contains("turned off"));
        let other = ConnectionProblem::Other { message: "i/o error: ConnectionReset".into() };
        let other = describe_problem(&other, TransportMode::Auto, &[]);
        assert!(other.contains("tries again") && !other.contains("i/o"));
    }

    #[test]
    fn battery_formatting() {
        let b = BatteryInfo { level_pct: 82, is_charging: true, charge_source: ChargeSource::Usb, temp_tenths_c: 314 };
        assert_eq!(battery_line(&b), "82% · Charging (USB) · 31.4 °C");
        let low = BatteryInfo { level_pct: 5, is_charging: false, charge_source: ChargeSource::None, temp_tenths_c: 0 };
        assert_eq!(battery_line(&low), "5%");
    }

    #[test]
    fn dialable_hosts_are_private_and_not_loopback() {
        assert!(is_dialable_lan_host(" 192.168.1.9 "));
        assert!(is_dialable_lan_host("169.254.3.4"));
        assert!(!is_dialable_lan_host("127.0.0.1"));
        assert!(!is_dialable_lan_host("8.8.8.8"));
        assert!(!is_dialable_lan_host("nonsense"));
    }

    #[test]
    fn a_keyring_counts_when_the_keys_are_in_it() {
        let caps = conduit_platform::caps::Capabilities { secret_service: true, ..Default::default() };
        let mut d = StateData { caps: Some(caps), ..Default::default() };
        let mut after = |at| {
            d.secret_location = at;
            d.settle_keyring();
            d.caps.as_ref().is_some_and(|c| c.secret_service)
        };
        assert!(after(None));
        assert!(!after(Some(SecretLocation::File)));
        assert!(after(Some(SecretLocation::SecretService)));
    }

    #[test]
    fn a_phone_that_was_just_paired_gets_a_moment_to_answer() {
        use ConnectionProblem as P;
        let snap = |state, problem| SessionSnapshot { state, route: ActiveRoute::Disconnected, epoch: 1, peer: None, problem };
        let refused = || snap(ConnState::Reconnecting, Some(P::ConnectionRefused));
        let mut d = StateData { paired_at: Some(std::time::Instant::now()), ..Default::default() };
        apply_session(&mut d, refused());
        assert_eq!(d.session.problem, None);
        apply_session(&mut d, snap(ConnState::Reconnecting, Some(P::TurnedOffOnPhone)));
        assert_eq!(d.session.problem, Some(P::TurnedOffOnPhone), "what the phone itself says is no guess");
        apply_session(&mut d, snap(ConnState::Active, None));
        apply_session(&mut d, snap(ConnState::Reconnecting, Some(P::LocalNetworkBlocked)));
        assert_eq!(d.session.problem, None, "its adb starts anew once Wireless scrcpy is armed");
        d.paired_at = std::time::Instant::now().checked_sub(OPENS_ITS_DOOR);
        apply_session(&mut d, refused());
        assert_eq!(d.session.problem, Some(P::ConnectionRefused), "the moment is over");
    }

    #[test]
    fn a_paired_phone_that_is_away_never_asks_for_a_qr_code() {
        let mut d = StateData { paired: Some(None), ..Default::default() };
        assert_eq!(d.next_step(), NextStep::Pair);
        d.paired = Some(Some(PairedSummary { peer_id: "p".into(), name: "Phone".into(), last_lan_host: None }));
        assert_eq!(d.next_step(), NextStep::Connect);
        d.client_alive = true;
        d.session.state = ConnState::Reconnecting;
        assert_eq!(d.next_step(), NextStep::Wait);

        use ConnectionProblem as P;
        for (p, step, label, says) in [
            (P::PausedOnPhone, NextStep::Wait, Some("Paused on phone"), "tap Reconnect"),
            (P::TurnedOffOnPhone, NextStep::Wait, Some("Off on phone"), "Turn it on"),
            (P::ConnectionRefused, NextStep::TryNow, Some("Not answering"), "isn't running on the phone"),
            (P::PhoneUnreachable, NextStep::TryNow, Some("Not answering"), "connects by itself"),
            (P::NoLanAddress, NextStep::TryNow, None, "plug in USB"),
            (P::UsbUnavailable, NextStep::TryNow, None, "Plug in USB"),
        ] {
            d.session.problem = Some(p);
            let text = d.problem_text().unwrap_or_default();
            assert_eq!((d.next_step(), d.problem_label()), (step, label), "{text}");
            assert!(text.contains(says) && text.contains("No QR code needed"), "{text}");
        }
        // Only a refused key leads to pairing, and that is "Pair again".
        d.session.problem = Some(P::AuthRejected);
        assert_eq!((d.next_step(), d.problem_label()), (NextStep::PairAgain, Some("Pair again")));
        // With several phones it may have been another one that refused.
        d.phones = vec![PhoneInfo { peer_id: "b".into(), ..Default::default() }, PhoneInfo { peer_id: "c".into(), ..Default::default() }];
        assert_eq!((d.next_step(), d.problem_label()), (NextStep::TryNow, Some("Not answering")));
        assert!(d.problem_text().unwrap_or_default().contains("isn't answering"));
        d.phones.clear();
        d.session.state = ConnState::Active;
        assert_eq!((d.next_step(), d.problem_label()), (NextStep::Wait, None));
    }
}
