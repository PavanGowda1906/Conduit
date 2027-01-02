//! Session lifecycle: what `AppDelegate` + `TunnelModel` + `PairingController` do on macOS, for
//! any number of paired phones of which one is active.
//!
//! * [`start`]: locate adb, read the paired phones from the secret store (off the main thread),
//!   and connect to the active one. Only then are the stored keys tidied (a pairing of an older
//!   build is adopted), which never asks for a password.
//! * A keyring that is missing or locked is its own state (`StateData::keyring`): the known phones
//!   stay listed, Try again asks, and it goes on by itself once the keyring says something.
//! * [`switch_to`]: makes another paired phone the active one. The window shows it at once with
//!   what is remembered about it; what still runs on the old phone ends in the background with
//!   the old client; the new client dials its last address and its mDNS answers in parallel.
//!   Every switch gives the hub a new generation, so nothing that is still in flight for one
//!   phone (events, answers, a client being built) can reach the state of the next.
//! * [`handle_event`]: folds every [`HubEvent`] into [`AppState`] and runs the side effects:
//!   fetch `sys.lan` / permissions when a session goes live, keep a 15 s latency probe, remember
//!   the phone's Wi-Fi address and USB serial, reconnect when the cable is plugged in, show
//!   phone alerts.
//! * [`after_pairing`] / [`unpair`]: add or remove one phone and tear its client down (R-01).
//! * Presence: one mDNS browse for all phones; a resume or a network change dials at once.
//!
//! Secrets: a session key travels from the secret store into `ClientConfig` as a
//! `Zeroizing<Vec<u8>>` and is never copied into GTK state.

use crate::client::{error_text, ClientConfig, HubEvent};
use crate::state::{
    apply_session, apply_telemetry, apply_usb_cable, empty_telemetry, Changes, PairedSummary, PairingActivity, PhoneInfo,
    SecretLocation, StateData,
};
use crate::ui::{Ctx, Section};
use conduit_ffi::{
    ActiveRoute, ConnState, ConnectionProblem, LanEndpoint, NotificationEvent, TelemetryUpdate, TransportMode, UsbCable,
    UsbPhoneState, UsbPolicy, COMPANION_PORT,
};
use conduit_protocol::ble::BleKeys;
use conduit_platform::lan::{self, EndpointCandidate, EndpointSources};
use conduit_platform::network::{self, LinkEvent};
use conduit_platform::secrets::{
    self, KeyringTrouble, PairedDevice, SecretBackend, SecretError, SecretStore, StoredPhone, StoredPhones,
};
use conduit_platform::settings::{Settings, TransportModeSetting};
use conduit_platform::upstream;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const LATENCY_INTERVAL: Duration = Duration::from_secs(15);
const POST_PAIR_GRACE: Duration = Duration::from_millis(300);
/// How long "Ring phone" rings (the phone clamps to 1-30 s).
const RING_DURATION: Duration = Duration::from_secs(30);
/// Settings key: the user closed the keyring's prompt. Later starts wait for the keyring to be
/// unlocked instead of asking each time.
const KEY_KEYRING_QUIET: &str = "keyring_quiet";
/// Settings key: how many starts in a row found the keyring open. Pairings kept in files move into
/// it only after [`STEADY_STARTS`]: a keyring that only runs sometimes would take them along.
const KEY_KEYRING_STARTS: &str = "keyring_starts";
const STEADY_STARTS: u64 = 3;
/// The keyring's window is often behind this one: Conduit says that it waits for it.
const KEYRING_ASKS_AFTER: Duration = Duration::from_millis(1_500);
/// Shortest and longest wait between two looks at a keyring that says something changed.
const KEYRING_AGAIN_MIN: Duration = Duration::from_secs(3);
const KEYRING_AGAIN_MAX: Duration = Duration::from_secs(60);
/// How long the active phone must be away before another one is offered.
const OFFER_AFTER: Duration = Duration::from_secs(8);

/// What is known about the paired phones besides the settings. Main thread only.
#[derive(Default)]
struct Roster {
    /// Every phone with a key, in the order they were paired.
    phones: Vec<StoredPhone>,
    /// Last battery level and charging state of each phone (memory only).
    battery: HashMap<String, (u8, bool)>,
    /// The mDNS browse for all of them.
    discovery: Option<lan::Discovery>,
    /// Phones whose last client is still finishing (PC Mode restoring their settings).
    leaving: Vec<String>,
    /// Phones that refused this computer's key when it last dialled them.
    rejected: HashSet<String>,
    /// Phones whose key can't be read right now.
    no_key: HashSet<String>,
    /// Recognise each phone's rotating mDNS tag. Made from its key, which is not kept here.
    links: HashMap<String, Arc<BleKeys>>,
    /// Phones an automatic switch already tried without reaching them.
    auto_tried: HashSet<String>,
}

thread_local! {
    static ROSTER: RefCell<Roster> = RefCell::new(Roster::default());
    /// Bumped whenever the roster changes; a list read before that is read again.
    static ROSTER_GEN: Cell<u64> = const { Cell::new(0) };
    /// The list of phones is being read / the stored keys are being tidied.
    static LOADING: Cell<bool> = const { Cell::new(false) };
    /// Try again was pressed while the list was being read without a prompt.
    static ASKED: Cell<bool> = const { Cell::new(false) };
    static TIDYING: Cell<bool> = const { Cell::new(false) };
    /// Runs while a key is out of reach.
    static KEYRING_WATCH: RefCell<Option<glib::JoinHandle<()>>> = const { RefCell::new(None) };
    /// Bumped whenever the latency loop must stop; a loop exits when its generation is stale.
    static LATENCY_GEN: Cell<u64> = const { Cell::new(0) };
    /// Bumped by every endpoint recomputation; a stale result is not pushed.
    static ENDPOINT_GEN: Cell<u64> = const { Cell::new(0) };
    /// Bumped by every ring start / stop; a stale 30 s deadline does nothing.
    static RING_GEN: Cell<u64> = const { Cell::new(0) };
    /// Bumped when the active phone comes or goes; a stale offer of another phone is not made.
    static OFFER_GEN: Cell<u64> = const { Cell::new(0) };
}

fn bump(gen: &'static std::thread::LocalKey<Cell<u64>>) -> u64 {
    gen.with(|g| {
        let n = g.get().wrapping_add(1);
        g.set(n);
        n
    })
}

pub fn mode_from_setting(m: TransportModeSetting) -> TransportMode {
    match m {
        TransportModeSetting::Auto => TransportMode::Auto,
        TransportModeSetting::UsbOnly => TransportMode::UsbOnly,
        TransportModeSetting::WifiOnly => TransportMode::WifiOnly,
    }
}

pub fn mode_to_setting(m: TransportMode) -> TransportModeSetting {
    match m {
        TransportMode::Auto => TransportModeSetting::Auto,
        TransportMode::UsbOnly => TransportModeSetting::UsbOnly,
        TransportMode::WifiOnly => TransportModeSetting::WifiOnly,
    }
}

/// Startup: find adb, then read the pairing and connect if paired.
pub fn start(ctx: &Ctx) {
    let mode = mode_from_setting(ctx.settings.borrow().transport_mode);
    ctx.state.update(Changes::SESSION, move |d| d.transport_mode = mode);
    watch_ring(ctx);
    sync_live_settings(ctx);
    let c = ctx.clone();
    ctx.hub.subscribe(move |ev| {
        if let HubEvent::ClientChanged(alive) = ev {
            let alive = *alive;
            c.state.update(Changes::SESSION, move |d| d.client_alive = alive);
        }
    });
    watch_links(ctx);
    crate::behind_router::start(ctx);
    crate::auto_pair::start(ctx);
    crate::phone_app_update::start(ctx);
    crate::by_bluetooth::start(ctx);
    let c = ctx.clone();
    glib::timeout_add_seconds_local(30, move || {
        // Wireless Mode switched, or the phone on another network: failover needs its addresses of now.
        if c.state.with(StateData::is_active) {
            ask_phone_lan(&c);
        }
        glib::ControlFlow::Continue
    });
    locate_adb(ctx, {
        let ctx = ctx.clone();
        move || load_phones(&ctx, Load::Start)
    });
}

/// Locates adb (Settings override, then `AdbPath::discover`) off the main thread.
pub fn locate_adb(ctx: &Ctx, then: impl FnOnce() + 'static) {
    let configured = ctx.settings.borrow().adb_path.clone().filter(|p| !p.trim().is_empty());
    let ctx2 = ctx.clone();
    ctx.hub.spawn_blocking(
        move || match configured {
            Some(p) => conduit_adb::AdbPath::from_path(p.trim()),
            None => conduit_adb::AdbPath::discover(),
        },
        move |path: Option<conduit_adb::AdbPath>| {
            if path.is_none() {
                log::info!("adb not found; USB features are off until it is installed");
            }
            *ctx2.adb.borrow_mut() = path.map(conduit_adb::Adb::new);
            ctx2.state.touch(Changes::CAPS);
            then();
        },
    );
}

/// Why the list of phones is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Load {
    Start,
    /// The keyring said something: never shows a prompt.
    Keyring,
    /// The user pressed Try again.
    Asked,
}

/// Reads which phones are paired and connects to the active one, unless that is under way.
fn load_phones(ctx: &Ctx, why: Load) {
    if why == Load::Asked {
        show_connecting(ctx);
    }
    if LOADING.with(|l| l.replace(true)) {
        if why == Load::Asked {
            ASKED.with(|a| a.set(true));
        }
        return;
    }
    let quiet = match why {
        Load::Start => keyring_quiet(ctx),
        Load::Keyring => true,
        Load::Asked => false,
    };
    if !quiet {
        let ctx = ctx.clone();
        glib::timeout_add_local_once(KEYRING_ASKS_AFTER, move || {
            if LOADING.with(Cell::get) && conduit_platform::secrets::is_asking() {
                ctx.state.update(Changes::PAIRING | Changes::SESSION, |d| d.keyring_asks = true);
            }
        });
    }
    let seen = ROSTER_GEN.with(Cell::get);
    let ctx2 = ctx.clone();
    ctx.hub.spawn(
        async move {
            let store = SecretStore::open().await;
            let store = if quiet { store.quiet() } else { store };
            (store.backend(), store.phones().await)
        },
        move |(backend, listed): (SecretBackend, StoredPhones)| {
            LOADING.with(|l| l.set(false));
            if ASKED.with(|a| a.take()) && why != Load::Asked {
                return load_phones(&ctx2, Load::Asked);
            }
            if ROSTER_GEN.with(Cell::get) != seen {
                return load_phones(&ctx2, why); // paired or unpaired meanwhile
            }
            phones_read(&ctx2, why, backend, listed);
        },
    );
}

fn phones_read(ctx: &Ctx, why: Load, backend: SecretBackend, listed: StoredPhones) {
    let location = match backend {
        SecretBackend::SecretService => SecretLocation::SecretService,
        SecretBackend::File => SecretLocation::File,
    };
    let open = backend == SecretBackend::SecretService && listed.trouble.is_none();
    note_keyring(ctx, listed.trouble.as_ref(), (why == Load::Start).then_some(open));
    let unreadable = listed.unreadable;
    let was_blocked = ctx.state.with(|d| d.needs_keyring().is_some());
    let (phones, no_key, trouble) = with_known(&ctx.settings.borrow(), listed);
    ROSTER.with(|r| r.borrow_mut().no_key = no_key);
    let shown = trouble.clone();
    ctx.state.update(Changes::PAIRING | Changes::SESSION | Changes::CAPS, move |d| {
        d.secret_location = Some(location);
        d.keyring = shown;
        d.keyring_asks = false;
        d.settle_keyring();
    });
    adopt_phones(ctx, phones);
    watch_keyring(ctx);
    if !ctx.settings.borrow().unpair_pending.is_empty() {
        tidy_keys(ctx);
    }
    let Some(peer) = first_active(&ctx.settings.borrow(), &stored_ids()) else {
        let error = (unreadable > 0).then(|| "The stored pairing can't be read. Pair the phone again.".to_owned());
        // Locked: there is a phone, only its name is unknown.
        let unnamed = trouble.map(|_| PairedSummary { peer_id: String::new(), name: "Your phone".into(), last_lan_host: None });
        return ctx.state.update(Changes::ALL, move |d| {
            d.paired = Some(unnamed);
            d.client_alive = false;
            d.session.state = ConnState::Disconnected;
            d.last_error = error;
        });
    };
    let same = active_peer(ctx).as_deref() == Some(peer.as_str());
    let trying = ctx.state.with(|d| d.client_alive);
    // Has its client, or the user pressed Disconnect, or it is another phone's key that came back.
    let leave_it = match why {
        Load::Start => false,
        Load::Keyring => !was_blocked,
        Load::Asked => !trying,
    };
    if same && (ctx.hub.has_client() || leave_it) {
        return;
    }
    if !same {
        show_phone(ctx, &peer);
    }
    if ROSTER.with(|r| r.borrow().no_key.contains(&peer)) {
        return stop_connecting(ctx, None);
    }
    connect_phone(ctx, &peer);
}

/// The phones to list: every one with a key, and those the settings know whose key the keyring
/// does not give right now. Those are paired all the same. The last value says why, if it matters.
fn with_known(s: &Settings, listed: StoredPhones) -> (Vec<StoredPhone>, HashSet<String>, Option<KeyringTrouble>) {
    let StoredPhones { mut phones, trouble, .. } = listed;
    let unpaired = |peer: &String| s.unpair_pending.contains(peer);
    phones.retain(|p| !unpaired(&p.peer_id));
    let mut no_key = HashSet::new();
    for p in s.phones.iter().filter(|p| !unpaired(&p.peer_id)) {
        if !phones.iter().any(|q| q.peer_id == p.peer_id) {
            no_key.insert(p.peer_id.clone());
            phones.push(StoredPhone { peer_id: p.peer_id.clone(), name: p.name.clone(), last_lan_host: None });
        }
    }
    let trouble = match trouble {
        // Every key is in a file: there never was a keyring.
        Some(KeyringTrouble::Away) if no_key.is_empty() => None,
        None if !no_key.is_empty() => Some(KeyringTrouble::NoKey),
        t => t,
    };
    (phones, no_key, trouble)
}

/// Remembers whether the user wants to be asked, and (at a start) whether the keyring was open.
fn note_keyring(ctx: &Ctx, trouble: Option<&KeyringTrouble>, open_at_start: Option<bool>) {
    let mut next = ctx.settings.borrow().clone();
    match trouble {
        Some(KeyringTrouble::Locked { dismissed: true }) => {
            next.extra.insert(KEY_KEYRING_QUIET.into(), true.into());
        }
        None => {
            next.extra.remove(KEY_KEYRING_QUIET);
        }
        Some(_) => {}
    }
    match open_at_start {
        Some(true) => {
            let n = keyring_starts(&next).saturating_add(1).min(STEADY_STARTS);
            next.extra.insert(KEY_KEYRING_STARTS.into(), n.into());
        }
        Some(false) => {
            next.extra.remove(KEY_KEYRING_STARTS);
        }
        None => {}
    }
    if next != *ctx.settings.borrow() {
        ctx.update_settings(move |s| *s = next);
    }
}

fn keyring_quiet(ctx: &Ctx) -> bool {
    ctx.settings.borrow().extra.contains_key(KEY_KEYRING_QUIET)
}

fn keyring_starts(s: &Settings) -> u64 {
    s.extra.get(KEY_KEYRING_STARTS).and_then(serde_json::Value::as_u64).unwrap_or(0)
}

/// Looks again whenever the keyring says something, for as long as a key is out of reach.
fn watch_keyring(ctx: &Ctx) {
    let needed = ctx.state.with(|d| d.keyring.is_some()) || !ctx.settings.borrow().unpair_pending.is_empty();
    let running = KEYRING_WATCH.with(|w| w.borrow().is_some());
    if needed == running {
        return;
    }
    if !needed {
        if let Some(w) = KEYRING_WATCH.with(|w| w.borrow_mut().take()) {
            w.abort();
        }
        return;
    }
    let ctx = ctx.clone();
    let watch = glib::spawn_future_local(async move {
        let mut said = {
            let _runtime = ctx.hub.runtime().enter();
            secrets::watch()
        };
        // Reading may make a service say something itself: less and less often then.
        let mut pause = KEYRING_AGAIN_MIN;
        let mut last = std::time::Instant::now();
        while said.recv().await.is_some() {
            while said.try_recv().is_ok() {}
            if last.elapsed() > 2 * pause {
                pause = KEYRING_AGAIN_MIN;
            }
            load_phones(&ctx, Load::Keyring);
            glib::timeout_future(pause).await;
            last = std::time::Instant::now();
            pause = (2 * pause).min(KEYRING_AGAIN_MAX);
        }
        // No session bus (any more): the next look at the keys tries again.
        KEYRING_WATCH.with(|w| w.borrow_mut().take());
    });
    KEYRING_WATCH.with(|w| w.borrow_mut().replace(watch));
}

/// Everything about the stored keys that can wait until the phone is being dialled, and never
/// shows a prompt: finishes unpairings the keyring missed, gives a pairing of an older build its
/// own item, and keeps that build's copy on the active phone.
fn tidy_keys(ctx: &Ctx) {
    if TIDYING.with(|t| t.replace(true)) {
        return;
    }
    let active = active_peer(ctx).filter(|p| !p.is_empty());
    let (pending, steady) = {
        let s = ctx.settings.borrow();
        (s.unpair_pending.clone(), keyring_starts(&s) >= STEADY_STARTS)
    };
    let (ctx2, of) = (ctx.clone(), active.clone());
    ctx.hub.spawn(
        async move {
            let store = SecretStore::open().await.quiet();
            let mut removed = Vec::new();
            for peer in pending {
                // A locked KeePassXC database looks empty: gone is only what was seen.
                let seen = matches!(store.load_phone(&peer).await, Ok(Some(_)));
                if seen && store.remove_phone(&peer).await.is_ok() {
                    removed.push(peer);
                }
            }
            (removed, store.tidy(active.as_deref(), steady).await.moved)
        },
        move |(removed, moved): (Vec<String>, usize)| {
            TIDYING.with(|t| t.set(false));
            if moved > 0 {
                log::info!("{moved} pairing(s) moved to one item per phone");
            }
            if !removed.is_empty() {
                log::info!("{} unpaired key(s) deleted now that the keyring is back", removed.len());
                ctx2.update_settings(move |s| s.unpair_pending.retain(|p| !removed.contains(p)));
                watch_keyring(&ctx2);
            }
            // Switched meanwhile: the copy is the wrong phone's.
            if active_peer(&ctx2).filter(|p| !p.is_empty()) != of {
                tidy_keys(&ctx2);
            }
        },
    );
}

/// The roster becomes `phones`: every one gets a settings entry, and the browse for them starts.
fn adopt_phones(ctx: &Ctx, phones: Vec<StoredPhone>) {
    bump(&ROSTER_GEN);
    let mut next = ctx.settings.borrow().clone();
    for p in &phones {
        next.adopt_lan_host(&p.peer_id, p.last_lan_host.as_deref());
        let e = next.phone_entry(&p.peer_id);
        if e.name.trim().is_empty() {
            e.name = p.name.clone();
        }
    }
    let order: Vec<String> = next.phones.iter().map(|p| p.peer_id.clone()).collect();
    if next != *ctx.settings.borrow() {
        ctx.update_settings(move |s| *s = next);
    }
    ROSTER.with(|r| {
        let mut r = r.borrow_mut();
        r.phones = phones;
        r.phones.sort_by_key(|p| order.iter().position(|o| *o == p.peer_id));
    });
    ensure_discovery(ctx);
    refresh_links(ctx);
    publish_phones(ctx);
}

fn stored_ids() -> Vec<String> {
    ROSTER.with(|r| r.borrow().phones.iter().map(|p| p.peer_id.clone()).collect())
}

/// The phone to start with: the saved one, else the one used last, else the first.
fn first_active(s: &Settings, stored: &[String]) -> Option<String> {
    if let Some(a) = s.active_phone.as_ref().filter(|a| stored.contains(a)) {
        return Some(a.clone());
    }
    let seen = |id: &String| s.phone(id).and_then(|p| p.last_seen_ms).unwrap_or(0);
    stored.iter().rev().max_by_key(|id| seen(id)).cloned()
}

fn active_peer(ctx: &Ctx) -> Option<String> {
    ctx.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()))
}

/// Connects to the active phone: wakes the client that exists, or builds one.
pub fn load_and_connect(ctx: &Ctx) {
    if ctx.state.with(|d| d.pairing == PairingActivity::Unpairing) {
        return;
    }
    if ctx.hub.has_client() {
        ctx.hub.connect();
    } else if ctx.state.with(|d| d.needs_keyring().is_some()) {
        load_phones(ctx, Load::Asked);
    } else if let Some(peer) = active_peer(ctx) {
        connect_phone(ctx, &peer);
    }
}

/// Everything about USB serials the client of `peer` must know.
fn usb_policy(s: &Settings, peer: &str, stored: &[String]) -> UsbPolicy {
    let serial = |id: &str| {
        s.phone(id).and_then(|p| p.usb_serial.clone()).filter(|x| conduit_adb::Serial::parse(x).is_ok())
    };
    UsbPolicy {
        known: serial(peer),
        foreign: stored.iter().filter(|id| *id != peer).filter_map(|id| serial(id)).collect(),
        strict: stored.len() > 1,
    }
}

/// Builds the client for `peer` and connects. The first dial already has every known address;
/// whatever mDNS adds later is pushed as it comes. Overtaken by the next switch at any point.
fn connect_phone(ctx: &Ctx, peer: &str) {
    let (ctx, peer) = (ctx.clone(), peer.to_owned());
    let generation = ctx.hub.generation();
    show_connecting(&ctx);
    glib::spawn_future_local(async move {
        // Back to a phone whose previous client is still finishing: two sessions of this
        // computer would throw each other off the phone, so the old one ends first.
        while ROSTER.with(|r| r.borrow().leaving.contains(&peer)) {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        if ctx.hub.generation() != generation {
            return;
        }
        let inputs = endpoint_inputs(&ctx);
        let (id, quiet) = (peer.clone(), keyring_quiet(&ctx));
        let loaded = ctx
            .hub
            .run(async move {
                let endpoints = tokio::task::spawn_blocking(move || dial_list_now(&inputs)).await.unwrap_or_default();
                let store = SecretStore::open().await;
                let store = if quiet { store.quiet() } else { store };
                (store.load_phone(&id).await, endpoints)
            })
            .await;
        if ctx.hub.generation() != generation {
            return;
        }
        let Some((loaded, endpoints)) = loaded else {
            return stop_connecting(&ctx, Some("Couldn't start the connection.".to_owned()));
        };
        let trouble = match loaded {
            Ok(Some(dev)) => Ok(dev),
            Ok(None) => Err(KeyringTrouble::NoKey),
            Err(SecretError::Codec(e)) => {
                let why = format!("This phone's pairing can't be read ({e}). Unpair it and pair again.");
                return stop_connecting(&ctx, Some(why));
            }
            Err(e) => Err((&e).into()),
        };
        let dev = match trouble {
            Ok(dev) => dev,
            Err(t) => return key_out_of_reach(&ctx, &peer, t),
        };
        if ROSTER.with(|r| r.borrow_mut().no_key.remove(&peer)) {
            publish_phones(&ctx);
            if ROSTER.with(|r| r.borrow().no_key.is_empty()) {
                ctx.state.update(Changes::PAIRING, |d| d.keyring = None);
                watch_keyring(&ctx);
            }
        }
        let PairedDevice { secret, .. } = dev;
        if let Some(link) = link_of(&secret) {
            note_link(&peer, link);
        }
        let s = ctx.settings.borrow().clone();
        let cfg = ClientConfig {
            secret,
            adb_path: ctx.adb().map(|a| a.path().as_path().to_string_lossy().into_owned()),
            usb_policy: usb_policy(&s, &peer, &stored_ids()),
            transport_mode: mode_from_setting(s.transport_mode),
            hide_sensitive_apps: s.hide_sensitive_apps,
            clipboard_autosync: s.clipboard_autosync,
            lan_endpoints: endpoints.clone(),
        };
        let hosts: Vec<String> = endpoints.into_iter().map(|e| e.host).collect();
        ctx.state.update(Changes::SESSION, move |d| d.lan_hosts = hosts);
        let ctx2 = ctx.clone();
        ctx.hub.start(cfg, move |r| match r {
            Ok(()) => {
                recompute_endpoints(&ctx2);
                offer_later(&ctx2);
                tidy_keys(&ctx2);
            }
            Err(e) => {
                stop_connecting(&ctx2, Some(format!("Couldn't start the connection: {}", error_text(&e))));
            }
        });
    });
}

/// It says so at once, not when the client exists: the key and the address come first.
fn show_connecting(ctx: &Ctx) {
    ctx.state.update(Changes::SESSION, |d| {
        d.client_alive = true;
        if d.session.state == ConnState::Disconnected {
            d.session.state = ConnState::Connecting;
        }
    });
}

fn stop_connecting(ctx: &Ctx, why: Option<String>) {
    ctx.state.update(Changes::SESSION | Changes::ERROR, move |d| {
        d.client_alive = false;
        d.session.state = ConnState::Disconnected;
        d.last_error = why;
    });
}

/// The active phone is paired, but the keyring did not give its key.
fn key_out_of_reach(ctx: &Ctx, peer: &str, trouble: KeyringTrouble) {
    note_keyring(ctx, Some(&trouble), None);
    ROSTER.with(|r| r.borrow_mut().no_key.insert(peer.to_owned()));
    ctx.state.update(Changes::PAIRING, move |d| d.keyring = Some(trouble));
    publish_phones(ctx);
    stop_connecting(ctx, None);
    watch_keyring(ctx);
}

/// Makes `peer` the active phone. Returns at once: the state already shows it (its name, its last
/// known battery) while the connection comes up. Everything that ran on the previous phone ends;
/// PC Mode puts that phone's settings back before its client goes.
pub fn switch_to(ctx: &Ctx, peer: &str) {
    if active_peer(ctx).as_deref() == Some(peer) {
        return load_and_connect(ctx);
    }
    if !stored_ids().iter().any(|id| id == peer) || ctx.state.with(|d| d.pairing == PairingActivity::Unpairing) {
        return;
    }
    leave_active(ctx);
    show_phone(ctx, peer);
    connect_phone(ctx, peer);
}

/// Detaches the active phone: afterwards there is no client, no feature holds anything of that
/// phone, and what must still finish on it does so in the background.
fn leave_active(ctx: &Ctx) {
    stop_latency();
    bump(&OFFER_GEN);
    bump(&RING_GEN);
    let peer = active_peer(ctx);
    if ctx.state.with(StateData::is_active) {
        mark_seen(ctx);
    }
    // While its serial and bridge are still known.
    let finishing = crate::scrcpy_ui::existing().and_then(|s| s.leave_phone());
    let ringing = ctx.state.with(StateData::is_ringing);
    let client = ctx.hub.detach();
    ctx.hub.dispatch(&HubEvent::PhoneChanged);
    match (finishing, peer) {
        (finishing, Some(peer)) if finishing.is_some() || ringing => {
            ROSTER.with(|r| r.borrow_mut().leaving.push(peer.clone()));
            let hub = Rc::clone(&ctx.hub);
            glib::spawn_future_local(async move {
                if let Some(c) = client.clone().filter(|_| ringing) {
                    // Nobody could stop it from here afterwards.
                    let stop = async move { tokio::time::timeout(Duration::from_secs(2), c.ring_stop()).await.is_ok() };
                    hub.run(stop).await;
                }
                if let Some(finishing) = finishing {
                    finishing.await;
                }
                if let Some(c) = client {
                    hub.retire(c);
                }
                ROSTER.with(|r| {
                    let mut r = r.borrow_mut();
                    if let Some(i) = r.leaving.iter().position(|p| *p == peer) {
                        r.leaving.remove(i);
                    }
                });
            });
        }
        _ => {
            if let Some(c) = client {
                ctx.hub.retire(c);
            }
        }
    }
}

/// Settings that belong to a phone although they are kept with everyone's: each phone gets its
/// own back when it becomes the active one.
const PHONE_KEYS: [&str; 5] = [
    crate::ui::apps::KEY_PINNED,
    crate::ui::apps::KEY_RECENT,
    crate::features::phone_apps::KEY,
    crate::scrcpy_ui::prefs::KEY_PHONE_ASPECT,
    // A yes to one phone is no yes to the next.
    crate::features::remote_pc::KEY_REMOTE_PC_ALLOW,
];

/// Makes `to` the active phone in the settings and swaps in what belongs to it.
fn activate_in_settings(s: &mut Settings, to: &str) {
    let from = s.active_phone.replace(to.to_owned());
    if from.as_deref() == Some(to) {
        return;
    }
    // Without a previous phone (first start of this build) the loose values are this phone's.
    let Some(from) = from else { return };
    let mut kept = serde_json::Map::new();
    for key in PHONE_KEYS {
        if let Some(v) = s.extra.remove(key) {
            kept.insert(key.to_owned(), v);
        }
    }
    if let Some(armed) = crate::scrcpy_ui::prefs::take_armed(&mut s.extra) {
        kept.insert(ARMED_KEY.to_owned(), armed);
    }
    if let Some(p) = s.phone_mut(&from) {
        p.extra.extend(kept);
    }
    unpack_phone_keys(s, to);
}

/// Moves what was kept in the entry of `peer` back to where the pages read it.
fn unpack_phone_keys(s: &mut Settings, peer: &str) {
    let Some(p) = s.phone_mut(peer) else { return };
    let own: Vec<(&str, Option<serde_json::Value>)> = PHONE_KEYS.iter().map(|k| (*k, p.extra.remove(*k))).collect();
    let armed = p.extra.remove(ARMED_KEY);
    for (k, v) in own {
        if let Some(v) = v {
            s.extra.entry(k).or_insert(v);
        }
    }
    if let Some(a) = armed {
        crate::scrcpy_ui::prefs::put_armed(&mut s.extra, a);
    }
}

const ARMED_KEY: &str = "wireless_armed";

/// Shows `peer` as the active phone, with what is remembered about it.
fn show_phone(ctx: &Ctx, peer: &str) {
    if ctx.settings.borrow().active_phone.as_deref() != Some(peer) {
        let p = peer.to_owned();
        ctx.update_settings(move |s| activate_in_settings(s, &p));
        if let Some(s) = crate::scrcpy_ui::existing() {
            s.wireless.reload_prefs();
        }
    }
    let summary = {
        let s = ctx.settings.borrow();
        let e = s.phone(peer);
        PairedSummary {
            peer_id: peer.to_owned(),
            name: e.map(|e| e.display_name().to_owned()).unwrap_or_default(),
            last_lan_host: e.and_then(|e| e.last_lan_host.clone()),
        }
    };
    let battery = ROSTER.with(|r| r.borrow().battery.get(peer).copied());
    ctx.state.update(Changes::ALL, move |d| {
        reset_session(d);
        d.paired = Some(Some(summary));
        d.last_error = None;
        // Marked as stale: the last reading, not a live one.
        d.telemetry = battery.map(|(level, charging)| {
            let mut t = empty_telemetry();
            t.battery.level_pct = level;
            t.battery.is_charging = charging;
            t
        });
        d.telemetry_stale = d.telemetry.is_some();
    });
    publish_phones(ctx);
}

/// Rebuilds the list of phones the UI shows.
fn publish_phones(ctx: &Ctx) {
    let cable = ctx.state.with(|d| d.usb_cable.serial().map(str::to_owned));
    let phones = {
        let s = ctx.settings.borrow();
        ROSTER.with(|r| {
            let r = r.borrow();
            let nearby = r.discovery.as_ref().map(lan::Discovery::phones).unwrap_or_default();
            phone_list(&r.phones, &s, &nearby, cable.as_deref(), &r.battery, &r.no_key)
        })
    };
    if ctx.state.with(|d| d.phones == phones) {
        return;
    }
    ctx.state.update(Changes::PHONES, move |d| d.phones = phones);
}

fn phone_list(
    stored: &[StoredPhone],
    s: &Settings,
    nearby: &lan::Advertised,
    cable: Option<&str>,
    battery: &HashMap<String, (u8, bool)>,
    no_key: &HashSet<String>,
) -> Vec<PhoneInfo> {
    let mut used: HashMap<String, u32> = HashMap::new();
    stored
        .iter()
        .map(|p| {
            let e = s.phone(&p.peer_id);
            let own = e.map(|e| e.name.trim()).filter(|n| !n.is_empty()).unwrap_or(p.name.trim());
            let mut name = e.map(|e| e.display_name().to_owned()).unwrap_or_else(|| "Phone".to_owned());
            let n = used.entry(name.clone()).or_insert(0);
            *n += 1;
            if *n > 1 {
                name = format!("{name} ({n})");
            }
            PhoneInfo {
                peer_id: p.peer_id.clone(),
                model: (!own.is_empty() && e.is_some_and(|e| e.nickname.is_some())).then(|| own.to_owned()),
                name,
                nearby: nearby.contains_key(&p.peer_id),
                on_cable: cable.is_some() && e.and_then(|e| e.usb_serial.as_deref()) == cable,
                last_seen_ms: e.and_then(|e| e.last_seen_ms),
                battery: battery.get(&p.peer_id).copied(),
                no_key: no_key.contains(&p.peer_id),
            }
        })
        .collect()
}

/// Whether the phone that was just paired is one of the list. Every pairing gets a new id and a
/// phone keeps only its latest one, so an older entry of the same phone is dead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamePhone {
    New,
    /// Certainly this entry's phone (same USB serial): the new pairing takes its place.
    Replaces(String),
    /// It could be: only the user can tell.
    Ask { peer: String, name: String },
}

/// One entry of the list, as far as it helps to recognise its phone.
#[derive(Debug, Clone, Default)]
struct Known {
    peer: String,
    /// The phone's own name, as it gave it when it was paired.
    own_name: String,
    /// What the list calls it.
    label: String,
    serial: Option<String>,
    /// It refused this computer's key.
    rejected: bool,
}

/// `serial`: the USB serial the new pairing ran over; `again`: the entry it was started from.
///
/// Only the cable proves anything: the same serial is the same phone. A name is the phone's model,
/// which two phones share, and a phone that refused this computer's key may just have been the
/// wrong one behind an old address. Replacing an entry erases the only key to that phone, so these
/// only decide which entry the user is asked about.
fn same_phone(known: &[Known], name: &str, serial: Option<&str>, again: Option<&str>) -> SamePhone {
    if let Some(k) = known.iter().find(|k| serial.is_some() && k.serial.as_deref() == serial) {
        return SamePhone::Replaces(k.peer.clone());
    }
    let likely = known
        .iter()
        .filter(|k| k.own_name.trim().eq_ignore_ascii_case(name.trim()))
        // Two different serials: certainly two phones.
        .filter(|k| serial.is_none() || k.serial.is_none())
        // The first of the most likely ones.
        .min_by_key(|k| if again == Some(k.peer.as_str()) { 0 } else if k.rejected { 1 } else { 2 });
    match likely {
        Some(k) => SamePhone::Ask { peer: k.peer.clone(), name: k.label.clone() },
        None => SamePhone::New,
    }
}

fn known_phones(ctx: &Ctx) -> Vec<Known> {
    let labels: HashMap<String, String> =
        ctx.state.with(|d| d.phones.iter().map(|p| (p.peer_id.clone(), p.name.clone())).collect());
    let s = ctx.settings.borrow();
    ROSTER.with(|r| {
        let r = r.borrow();
        r.phones
            .iter()
            .map(|p| Known {
                peer: p.peer_id.clone(),
                own_name: p.name.clone(),
                label: labels.get(&p.peer_id).cloned().unwrap_or_else(|| p.name.clone()),
                serial: s.phone(&p.peer_id).and_then(|e| e.usb_serial.clone()),
                rejected: r.rejected.contains(&p.peer_id),
            })
            .collect()
    })
}

/// A phone was paired and its key is stored: it becomes the active phone. An older entry of the
/// same phone goes when that is certain; with [`SamePhone::Ask`] the caller asks and then calls
/// [`same_phone_confirmed`].
pub fn after_pairing(ctx: &Ctx, new: PairedSummary, usb_serial: Option<String>, again: Option<&str>) -> SamePhone {
    let known = known_phones(ctx);
    let same = same_phone(&known, &new.name, usb_serial.as_deref(), again);
    let replaces = match &same {
        SamePhone::Replaces(old) if *old != new.peer_id => Some(old.clone()),
        _ => None,
    };
    leave_active(ctx);
    crate::ui::phone_ready::forget();
    let peer = new.peer_id.clone();
    let (id, old) = (peer.clone(), replaces.clone());
    let summary = new.clone();
    ctx.update_settings(move |s| {
        let e = s.phone_entry(&id);
        e.name = summary.name;
        e.last_lan_host = conduit_platform::settings::normalize_host(summary.last_lan_host.as_deref());
        e.setup = Some(conduit_platform::settings::SetupCard::Waits);
        if let Some(old) = old {
            s.replace_phone(&old, &id);
        }
        // The pairing itself ran over this cable.
        if let Some(serial) = usb_serial {
            s.record_usb_serial(&id, &serial);
        }
    });
    let mut phones = ROSTER.with(|r| r.borrow().phones.clone());
    phones.retain(|p| p.peer_id != peer && Some(&p.peer_id) != replaces.as_ref());
    phones.push(StoredPhone { peer_id: peer.clone(), name: new.name, last_lan_host: None });
    adopt_phones(ctx, phones);
    if let Some(old) = replaces {
        remove_replaced_key(ctx, old);
    }
    show_phone(ctx, &peer);
    ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
    let (ctx2, generation) = (ctx.clone(), ctx.hub.generation());
    glib::timeout_add_local_once(POST_PAIR_GRACE, move || {
        if ctx2.hub.generation() == generation {
            connect_phone(&ctx2, &peer);
        }
    });
    same
}

/// A phone was paired by plugging it in. The phone in use stays in use, unless there is none or the new pairing
/// certainly is that same phone. Returns whether the new one is in use now.
pub fn after_auto_pairing(ctx: &Ctx, new: PairedSummary, serial: String) -> (bool, SamePhone) {
    let same = same_phone(&known_phones(ctx), &new.name, Some(&serial), None);
    let active = active_peer(ctx);
    if takes_over(active.as_deref(), &new.peer_id, &same) {
        return (true, after_pairing(ctx, new, Some(serial), None));
    }
    let id = new.peer_id.clone();
    let old = match &same {
        SamePhone::Replaces(old) => Some(old.clone()),
        _ => None,
    };
    let (gone, name) = (old.clone(), new.name.clone());
    ctx.update_settings(move |s| {
        let e = s.phone_entry(&id);
        e.name = name;
        // Shown once it is the phone in use.
        e.setup = Some(conduit_platform::settings::SetupCard::Waits);
        if let Some(old) = gone {
            s.replace_phone(&old, &id);
        }
        s.record_usb_serial(&id, &serial);
    });
    let mut phones = ROSTER.with(|r| r.borrow().phones.clone());
    phones.retain(|p| p.peer_id != new.peer_id && Some(&p.peer_id) != old.as_ref());
    phones.push(StoredPhone { peer_id: new.peer_id, name: new.name, last_lan_host: None });
    adopt_phones(ctx, phones);
    if let Some(old) = old {
        remove_replaced_key(ctx, old);
    }
    refresh_usb_policy(ctx);
    ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
    (false, same)
}

fn takes_over(active: Option<&str>, new: &str, same: &SamePhone) -> bool {
    match (active, same) {
        (None, _) => true,
        (Some(a), SamePhone::Replaces(old)) => a == old || a == new,
        (Some(a), _) => a == new,
    }
}

/// The phone plugged in as `new` is the one in use, listed as `old`: the new pairing takes over.
pub fn same_phone_takes_over(ctx: &Ctx, old: &str, new: &str) {
    let in_use = active_peer(ctx).as_deref() == Some(old);
    if in_use {
        leave_active(ctx);
    }
    same_phone_confirmed(ctx, old, new);
    if in_use {
        show_phone(ctx, new);
        connect_phone(ctx, new);
    }
}

/// The user says the phone just paired as `new` is the one listed as `old`.
pub fn same_phone_confirmed(ctx: &Ctx, old: &str, new: &str) {
    let ids = stored_ids();
    if old == new || !ids.iter().any(|i| i == old) || !ids.iter().any(|i| i == new) {
        return;
    }
    let (o, n) = (old.to_owned(), new.to_owned());
    ctx.update_settings(move |s| {
        s.replace_phone(&o, &n);
        if s.active_phone.as_deref() == Some(n.as_str()) {
            unpack_phone_keys(s, &n);
        }
    });
    let mut phones = ROSTER.with(|r| r.borrow().phones.clone());
    phones.retain(|p| p.peer_id != old);
    adopt_phones(ctx, phones);
    remove_replaced_key(ctx, old.to_owned());
    if let Some(s) = crate::scrcpy_ui::existing() {
        s.wireless.reload_prefs();
    }
    refresh_usb_policy(ctx);
    ctx.state.touch(Changes::PAIRING | Changes::SESSION);
}

fn remove_replaced_key(ctx: &Ctx, old: String) {
    ROSTER.with(|r| {
        let mut r = r.borrow_mut();
        r.battery.remove(&old);
        r.rejected.remove(&old);
        r.no_key.remove(&old);
    });
    let (ctx2, id) = (ctx.clone(), old.clone());
    ctx.hub.spawn(async move { SecretStore::open().await.remove_phone(&id).await }, move |r| {
        if let Err(e) = r {
            log::warn!("the replaced pairing is still stored: {e}");
            remove_later(&ctx2, old);
        }
    });
}

/// The key of an unpaired phone is still in the keyring: it is deleted when that is back.
fn remove_later(ctx: &Ctx, peer: String) {
    ctx.update_settings(move |s| {
        if !s.unpair_pending.contains(&peer) {
            s.unpair_pending.push(peer);
        }
    });
    watch_keyring(ctx);
}

/// The user's own name for a phone; empty goes back to the phone's.
pub fn rename(ctx: &Ctx, peer: &str, name: &str) {
    let name = Some(name.trim().to_owned()).filter(|n| !n.is_empty());
    let peer = peer.to_owned();
    ctx.update_settings(move |s| {
        if let Some(p) = s.phone_mut(&peer) {
            p.nickname = name.filter(|n| *n != p.name);
        }
    });
    publish_phones(ctx);
    ctx.state.touch(Changes::PAIRING | Changes::SESSION);
}

/// Unpairs one phone: removes its key and what is remembered about it, and nothing else. When it
/// was the active one, the phone used last before it takes over.
pub fn unpair(ctx: &Ctx, peer: &str) {
    if ctx.state.with(|d| d.pairing != PairingActivity::Idle) {
        return;
    }
    let was_active = active_peer(ctx).as_deref() == Some(peer);
    crate::auto_pair::will_unpair(ctx, peer);
    ctx.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Unpairing);
    if was_active {
        if let Some(s) = crate::scrcpy_ui::existing() {
            s.wireless.unpairing();
        }
        leave_active(ctx);
    }
    let (ctx2, peer) = (ctx.clone(), peer.to_owned());
    let no_key = ROSTER.with(|r| r.borrow().no_key.contains(&peer));
    glib::spawn_future_local(async move {
        // PC Mode's restore may still need the old client.
        while ROSTER.with(|r| r.borrow().leaving.contains(&peer)) {
            glib::timeout_future(Duration::from_millis(50)).await;
        }
        let id = peer.clone();
        let removed = ctx2.hub.run(async move { SecretStore::open().await.remove_phone(&id).await }).await;
        ctx2.state.update(Changes::PAIRING, |d| d.pairing = PairingActivity::Idle);
        // Its key can't be deleted now. Unpaired it is all the same, but not without a word.
        let later = match removed {
            Some(Err(SecretError::Unavailable)) => true,
            Some(Ok(())) => no_key,
            _ => false,
        };
        if later {
            remove_later(&ctx2, peer.clone());
        }
        if !later && !matches!(removed, Some(Ok(()))) {
            let why = match removed {
                Some(Err(e)) => format!("Unpair failed: {e}"),
                _ => "Unpair was interrupted".to_owned(),
            };
            ctx2.state.update(Changes::ERROR, move |d| d.last_error = Some(why));
            if was_active {
                connect_phone(&ctx2, &peer);
            }
            return;
        }
        forgotten(&ctx2, &peer, was_active);
        ctx2.toast(if later {
            "Unpaired. The keyring is out of reach, so the key is deleted from it when it's back"
        } else {
            "Phone unpaired"
        });
    });
}

fn forgotten(ctx: &Ctx, peer: &str, was_active: bool) {
    bump(&ROSTER_GEN);
    ROSTER.with(|r| {
        let mut r = r.borrow_mut();
        r.phones.retain(|p| p.peer_id != peer);
        r.battery.remove(peer);
        r.no_key.remove(peer);
        r.links.remove(peer);
        if r.phones.is_empty() {
            r.discovery = None;
        }
    });
    let next = first_active(&ctx.settings.borrow(), &stored_ids()).filter(|_| was_active);
    let (gone, to) = (peer.to_owned(), next.clone());
    ctx.update_settings(move |s| {
        if let Some(to) = &to {
            activate_in_settings(s, to);
        }
        s.forget_phone(&gone);
        if s.active_phone.is_none() {
            for key in PHONE_KEYS {
                s.extra.remove(key);
            }
            crate::scrcpy_ui::prefs::take_armed(&mut s.extra);
        }
    });
    if let Some(f) = crate::features::existing() {
        f.phone_apps.tidy();
    }
    if let Some(s) = crate::scrcpy_ui::existing().filter(|_| was_active) {
        s.wireless.reload_prefs();
    }
    publish_phones(ctx);
    match next {
        Some(next) => {
            show_phone(ctx, &next);
            connect_phone(ctx, &next);
        }
        None if was_active => ctx.state.update(Changes::ALL, |d| {
            reset_session(d);
            d.paired = Some(None);
            d.keyring = None;
            d.last_error = None;
        }),
        None => refresh_usb_policy(ctx),
    }
}

/// Tells the live client what is now known about USB serials, and re-reads the cable with it.
fn refresh_usb_policy(ctx: &Ctx) {
    let Some(peer) = active_peer(ctx) else { return };
    ctx.hub.set_usb_policy(usb_policy(&ctx.settings.borrow(), &peer, &stored_ids()));
    ctx.state.update(Changes::USB, |d| {
        let cable = d.usb_cable.clone();
        apply_usb_cable(d, cable);
    });
}

fn reset_session(d: &mut StateData) {
    *d = StateData {
        transport_mode: d.transport_mode,
        caps: d.caps.take(),
        tray_active: d.tray_active,
        notifier_active: d.notifier_active,
        secret_location: d.secret_location,
        keyring: d.keyring.take(),
        phones: std::mem::take(&mut d.phones),
        pairing: d.pairing,
        client_alive: d.client_alive,
        ..Default::default()
    };
}

/// Connect / Disconnect from a button or the tray.
pub fn toggle_connection(ctx: &Ctx) {
    let (paired, state, trying) = ctx.state.with(|d| (d.is_paired(), d.session.state, d.client_alive));
    if !paired {
        ctx.navigate(Section::Settings);
        crate::ui::pairing::present_qr(ctx);
        return;
    }
    if !ctx.hub.has_client() && trying {
        // Still reading the key: overtake that, so no client is built.
        ctx.hub.reset();
        ctx.state.update(Changes::SESSION, |d| {
            d.client_alive = false;
            d.session.state = ConnState::Disconnected;
        });
    } else if !ctx.hub.has_client() {
        load_and_connect(ctx);
    } else if state == ConnState::Disconnected {
        ctx.hub.connect();
    } else {
        ctx.hub.disconnect();
    }
}

/// "Try now": ends the wait before the next try (Conduit keeps trying by itself, every few
/// seconds). Starts the connection when it was stopped.
pub fn try_now(ctx: &Ctx) {
    let trying = ctx.state.with(|d| d.client_alive && d.session.state != ConnState::Disconnected);
    if trying {
        ctx.hub.probe_now();
        ctx.toast("Trying to reach the phone…");
    } else {
        toggle_connection(ctx);
    }
}

/// Starts the connection when it was stopped; says nothing.
pub fn connect_if_stopped(ctx: &Ctx) {
    let (paired, state, trying) = ctx.state.with(|d| (d.is_paired(), d.session.state, d.client_alive));
    if !paired || !ctx.hub.has_client() && trying {
        return; // nothing to connect, or the key is still being read
    }
    if !ctx.hub.has_client() {
        load_and_connect(ctx);
    } else if state == ConnState::Disconnected {
        ctx.hub.connect();
    }
}

pub fn set_transport_mode(ctx: &Ctx, mode: TransportMode) {
    ctx.hub.set_transport_mode(mode);
    ctx.update_settings(move |s| s.transport_mode = mode_to_setting(mode));
    ctx.state.update(Changes::SESSION, move |d| d.transport_mode = mode);
}

/// Turns clipboard Auto-Sync on or off: saves the setting, applies it to the live client and
/// says so. Every switch for it (Home, Settings, the status bar, Ctrl+K) ends up here or in
/// [`sync_live_settings`], so no switch only changes the saved value.
pub fn set_clipboard_autosync(ctx: &Ctx, on: bool) {
    ctx.update_settings(move |s| s.clipboard_autosync = on);
    ctx.hub.set_clipboard_autosync(on);
    ctx.toast(if on { "Shared clipboard on" } else { "Shared clipboard off" });
}

/// Pushes settings the live client applies itself (clipboard Auto-Sync, Hide Sensitive Apps)
/// whenever they change, whoever changed them. A page that only edits `Settings` still takes
/// effect at once.
fn sync_live_settings(ctx: &Ctx) {
    let last = Rc::new(Cell::new({
        let s = ctx.settings.borrow();
        (s.clipboard_autosync, s.hide_sensitive_apps)
    }));
    let c = ctx.clone();
    ctx.state.listen(move |_, ch| {
        if !ch.contains(Changes::SETTINGS) {
            return;
        }
        let now = {
            let s = c.settings.borrow();
            (s.clipboard_autosync, s.hide_sensitive_apps)
        };
        let before = last.replace(now);
        if now.0 != before.0 {
            c.hub.set_clipboard_autosync(now.0);
        }
        if now.1 != before.1 {
            c.hub.set_hide_sensitive_apps(now.1);
        }
    });
}

/// Rings the phone (30 s) or, while it rings, stops it.
pub fn toggle_ring(ctx: &Ctx) {
    if ctx.state.with(StateData::is_ringing) {
        stop_ring(ctx);
    } else {
        start_ring(ctx);
    }
}

/// Rings the phone for [`RING_DURATION`]. The ringing state is set at once (older companions
/// never push `telemetry.ring`) and ends by itself at the deadline.
pub fn start_ring(ctx: &Ctx) {
    if !ctx.state.with(StateData::is_active) {
        ctx.toast("Connect the phone to ring it");
        return;
    }
    let gen = bump(&RING_GEN);
    ctx.state.update(Changes::TELEMETRY, |d| d.ring_local = true);
    {
        let ctx = ctx.clone();
        glib::timeout_add_local_once(RING_DURATION, move || {
            if RING_GEN.with(Cell::get) == gen {
                ctx.state.update(Changes::TELEMETRY, |d| d.ring_local = false);
            }
        });
    }
    let ctx2 = ctx.clone();
    let ms = u32::try_from(RING_DURATION.as_millis()).unwrap_or(30_000);
    ctx.hub.call_quiet(
        move |c| async move { c.ring_start(ms).await },
        move |e| {
            if RING_GEN.with(Cell::get) == gen {
                ctx2.state.update(Changes::TELEMETRY, |d| d.ring_local = false);
            }
            ctx2.toast(&format!("Couldn't ring the phone: {}", error_text(&e)));
        },
    );
}

/// Stops the phone ringing (always sent, even when this computer thinks it already stopped).
pub fn stop_ring(ctx: &Ctx) {
    bump(&RING_GEN);
    ctx.state.update(Changes::TELEMETRY, |d| {
        d.ring_local = false;
        // The phone's own report follows; until then the stop shows at once.
        if let Some(t) = d.telemetry.as_mut() {
            t.is_ringing_phone = false;
        }
    });
    let ctx2 = ctx.clone();
    ctx.hub.call_quiet(
        |c| async move { c.ring_stop().await },
        move |e| ctx2.toast(&format!("Couldn't stop the ringing: {}", error_text(&e))),
    );
}

/// Keeps a "Phone is ringing" toast with Stop up for as long as the phone rings, whoever
/// started it. Installed once from [`start`].
fn watch_ring(ctx: &Ctx) {
    let was = Rc::new(Cell::new(false));
    let toast: Rc<RefCell<Option<adw::Toast>>> = Rc::new(RefCell::new(None));
    let ctx2 = ctx.clone();
    ctx.state.listen(move |d: &StateData, ch: Changes| {
        if !ch.contains(Changes::TELEMETRY | Changes::SESSION) {
            return;
        }
        let ringing = d.is_ringing();
        if was.replace(ringing) == ringing {
            return;
        }
        if let Some(t) = toast.borrow_mut().take() {
            t.dismiss();
        }
        if ringing {
            let c = ctx2.clone();
            let slot = Rc::clone(&toast);
            let t = ctx2.toasts.action("Phone is ringing", "Stop", 0, move || {
                slot.borrow_mut().take();
                stop_ring(&c);
            });
            *toast.borrow_mut() = t;
        }
    });
}

/// Applies one hub event to state and runs the side effects. Called on the main loop.
pub fn handle_event(ctx: &Ctx, ev: &HubEvent) {
    match ev {
        HubEvent::Session(snap) => {
            let (was_active, old_epoch) = ctx.state.with(|d| (d.is_active(), d.session.epoch));
            let snap = snap.clone();
            let now_active = snap.state == ConnState::Active;
            let epoch = snap.epoch;
            let wifi_host = match (&snap.state, &snap.route) {
                (ConnState::Active, ActiveRoute::Wifi { host, .. }) => Some(host.clone()),
                _ => None,
            };
            if snap.state != ConnState::Active {
                // State names only, never addresses or content.
                // The problem kind only: `Other` carries free text, so only its name is logged.
                let kind = snap.problem.as_ref().map(|p| match p {
                    ConnectionProblem::Other { .. } => "Other",
                    ConnectionProblem::LocalNetworkBlocked => "LocalNetworkBlocked",
                    ConnectionProblem::NoLanAddress => "NoLanAddress",
                    ConnectionProblem::PhoneUnreachable => "PhoneUnreachable",
                    ConnectionProblem::ConnectionRefused => "ConnectionRefused",
                    ConnectionProblem::AuthRejected => "AuthRejected",
                    ConnectionProblem::UsbUnavailable => "UsbUnavailable",
                    ConnectionProblem::PausedOnPhone => "PausedOnPhone",
                    ConnectionProblem::TurnedOffOnPhone => "TurnedOffOnPhone",
                });
                log::debug!("session: {:?} problem: {:?}", snap.state, kind);
            }
            if snap.problem == Some(ConnectionProblem::AuthRejected) {
                if let Some(p) = active_peer(ctx) {
                    ROSTER.with(|r| r.borrow_mut().rejected.insert(p));
                }
            }
            let medium = match &snap.route {
                ActiveRoute::Wifi { host, .. } if now_active => Some(conduit_platform::lan::link_kind(host)),
                _ => None,
            };
            ctx.state.update(Changes::SESSION | Changes::ERROR, move |d| {
                apply_session(d, snap);
                d.medium = medium.unwrap_or(d.medium);
            });
            if now_active && (!was_active || epoch != old_epoch) {
                log::info!("session active");
                let peer = active_peer(ctx);
                bump(&OFFER_GEN);
                ROSTER.with(|r| {
                    let mut r = r.borrow_mut();
                    r.auto_tried.clear();
                    if let Some(p) = &peer {
                        r.rejected.remove(p);
                    }
                });
                mark_seen(ctx);
                refresh_phone_info(ctx);
                start_latency(ctx);
            } else if !now_active && was_active {
                stop_latency();
                mark_seen(ctx);
                recheck_phones();
                offer_later(ctx);
                ctx.state.update(Changes::PHONE_INFO, |d| d.permissions = None);
                // The network may have changed under us: re-derive the dial list.
                recompute_endpoints(ctx);
            }
            if let Some(host) = wifi_host {
                if let Some(peer) = active_peer(ctx) {
                    crate::behind_router::phone_is_at(ctx, &peer, std::slice::from_ref(&host), true);
                }
                remember_lan_host(ctx, &host);
            }
        }
        HubEvent::UsbCable(cable) => {
            let was_present = ctx.state.with(|d| d.usb.state == UsbPhoneState::Present);
            let next = cable.clone();
            ctx.state.update(Changes::USB, move |d| {
                apply_usb_cable(d, next);
            });
            if let UsbCable::Mine(serial) = cable {
                remember_usb_serial(ctx, serial);
            }
            publish_phones(ctx);
            // Plugging the cable in connects a paired client that sits disconnected (macOS parity).
            let attaching = !was_present && matches!(cable, UsbCable::Mine(_) | UsbCable::Unproven(_));
            if attaching && ctx.hub.has_client() && ctx.state.with(|d| d.session.state == ConnState::Disconnected) {
                ctx.hub.connect();
            }
        }
        HubEvent::Telemetry(u) => {
            let u = u.clone();
            // The phone says the ringing ended (stopped on the phone or timed out there).
            if matches!(u, TelemetryUpdate::Ring { is_ringing: false }) {
                bump(&RING_GEN);
                ctx.state.update(Changes::TELEMETRY, |d| d.ring_local = false);
            }
            if let TelemetryUpdate::Battery { battery } | TelemetryUpdate::Snapshot { snapshot: conduit_ffi::TelemetryInfo { battery, .. } } = &u {
                remember_battery(ctx, (battery.level_pct.min(100), battery.is_charging));
            }
            ctx.state.update(Changes::TELEMETRY, move |d| apply_telemetry(&mut d.telemetry, &mut d.telemetry_stale, u));
        }
        HubEvent::Notification(NotificationEvent::Toast { item }) => ctx.toasts.alert(item),
        HubEvent::Notification(NotificationEvent::Removed { key }) => ctx.toasts.retract(key),
        HubEvent::Notification(_) | HubEvent::Clipboard(_) => {}
        HubEvent::ClientChanged(_) | HubEvent::PhoneChanged => {}
    }
}

fn remember_battery(ctx: &Ctx, now: (u8, bool)) {
    let Some(peer) = active_peer(ctx) else { return };
    if ROSTER.with(|r| r.borrow_mut().battery.insert(peer, now)) != Some(now) {
        publish_phones(ctx);
    }
}

/// A session over the cable proved which phone this serial is.
fn remember_usb_serial(ctx: &Ctx, serial: &str) {
    let Some(peer) = active_peer(ctx) else { return };
    let mut probe = ctx.settings.borrow().clone();
    if probe.record_usb_serial(&peer, serial) {
        ctx.update_settings(move |s| *s = probe);
        refresh_usb_policy(ctx);
    }
}

/// The active phone's session is open, or just ended: that is when it was last seen. Its own
/// name is known by now too.
fn mark_seen(ctx: &Ctx) {
    let (peer, model) = ctx.state.with(|d| {
        (d.paired_summary().map(|p| p.peer_id.clone()), d.session.peer.as_ref().map(|p| p.device_model.trim().to_owned()))
    });
    let Some(peer) = peer else { return };
    ctx.update_settings(move |s| {
        if let Some(p) = s.phone_mut(&peer) {
            p.last_seen_ms = Some(crate::features::policy::now_ms());
            if let Some(m) = model.filter(|m| !m.is_empty()) {
                p.name = m;
            }
        }
    });
    publish_phones(ctx);
}

/// `sys.lan` and permissions once per session; the phone's own hosts join the dial list.
pub fn refresh_phone_info(ctx: &Ctx) {
    ask_phone_info(ctx, |_| {});
}

/// [`refresh_phone_info`] because the user asked for it: a missing answer is said.
pub fn refresh_phone_info_now(ctx: &Ctx) {
    let ctx2 = ctx.clone();
    ask_phone_info(ctx, move |why| ctx2.toast(&format!("The phone did not say which permissions it has: {why}")));
}

fn ask_phone_info(ctx: &Ctx, failed: impl FnOnce(String) + 'static) {
    ask_phone_lan(ctx);
    let ctx3 = ctx.clone();
    ctx.hub.call(
        |c| async move { c.get_permissions().await },
        move |r| match r {
            Ok(p) => ctx3.state.update(Changes::PHONE_INFO, move |d| d.permissions = Some(p)),
            Err(e) => failed(error_text(&e)),
        },
    );
}

fn ask_phone_lan(ctx: &Ctx) {
    let ctx2 = ctx.clone();
    ctx.hub.call(
        |c| async move { c.get_lan_status().await },
        move |r| {
            if let Some(lan) = r.ok().filter(|lan| ctx2.state.with(|d| d.phone_lan.as_ref() != Some(lan))) {
                if let Some(peer) = active_peer(&ctx2) {
                    crate::behind_router::phone_is_at(&ctx2, &peer, &lan.hosts, false);
                }
                ctx2.state.update(Changes::PHONE_INFO, move |d| d.phone_lan = Some(lan));
                // `update` applies before the next idle; recompute after it.
                let ctx3 = ctx2.clone();
                glib::idle_add_local_once(move || recompute_endpoints(&ctx3));
            }
        },
    );
}

/// Browses `_conduit._tcp` once for every paired phone; every change updates who is nearby and
/// the active phone's dial list.
fn ensure_discovery(ctx: &Ctx) {
    let needed = ROSTER.with(|r| {
        let r = r.borrow();
        !r.phones.is_empty() && r.discovery.is_none()
    });
    if !needed {
        return;
    }
    let ctx2 = ctx.clone();
    ctx.hub.spawn_blocking(
        || lan::Discovery::start().map_err(|e| e.to_string()),
        move |r: Result<lan::Discovery, String>| {
            let disc = match r {
                Ok(d) => d,
                Err(e) => {
                    log::warn!("mDNS discovery unavailable: {e}");
                    return;
                }
            };
            let mut rx = disc.subscribe();
            let kept = ROSTER.with(|r| {
                let mut r = r.borrow_mut();
                // Unpaired meanwhile, or a second start won.
                let keep = !r.phones.is_empty() && r.discovery.is_none();
                if keep {
                    r.discovery = Some(disc);
                }
                keep
            });
            if !kept {
                return;
            }
            share_links();
            // tokio's watch receiver is executor-agnostic: awaited on the GLib loop. Dropping
            // the browse closes the channel, which ends this loop.
            glib::spawn_future_local(async move {
                let mut said = Vec::new();
                while rx.changed().await.is_ok() {
                    publish_phones(&ctx2);
                    recompute_endpoints(&ctx2);
                    // The phone itself says where it is: a key refused there earlier was refused
                    // by somebody else.
                    let now = own_adverts(&ctx2);
                    if gained(&said, &now) && !ctx2.state.with(StateData::is_active) {
                        ctx2.hub.probe_now();
                    }
                    said = now;
                    offer_later(&ctx2);
                }
            });
        },
    );
}

/// Reads the keys the tags of the phones in the list are recognised with, and hands them to the browse.
/// Never asks for the keyring: a phone whose key is out of reach gets its link when it is connected to.
fn refresh_links(ctx: &Ctx) {
    let missing: Vec<String> = ROSTER.with(|r| {
        let mut r = r.borrow_mut();
        let ids: HashSet<String> = r.phones.iter().map(|p| p.peer_id.clone()).collect();
        r.links.retain(|id, _| ids.contains(id));
        ids.into_iter().filter(|id| !r.links.contains_key(id)).collect()
    });
    share_links();
    if missing.is_empty() {
        return;
    }
    ctx.hub.spawn(
        async move {
            let store = SecretStore::open().await.quiet();
            let mut links = Vec::new();
            for id in missing {
                if let Ok(Some(dev)) = store.load_phone(&id).await {
                    links.extend(link_of(&dev.secret).map(|l| (id, l)));
                }
            }
            links
        },
        |links| {
            for (id, link) in links {
                note_link(&id, link);
            }
        },
    );
}

fn link_of(secret: &[u8]) -> Option<Arc<BleKeys>> {
    BleKeys::derive(secret).ok().map(Arc::new)
}

/// What recognises `peer` by its rotating names, once its key was read.
pub fn phone_link(peer: &str) -> Option<Arc<BleKeys>> {
    ROSTER.with(|r| r.borrow().links.get(peer).cloned())
}

fn note_link(peer: &str, link: Arc<BleKeys>) {
    let added = ROSTER.with(|r| {
        let mut r = r.borrow_mut();
        // Unpaired while its key was being read.
        let known = r.phones.iter().any(|p| p.peer_id == peer);
        known && r.links.insert(peer.to_owned(), link).is_none()
    });
    if added {
        share_links();
    }
}

fn share_links() {
    ROSTER.with(|r| {
        let r = r.borrow();
        if let Some(d) = &r.discovery {
            d.set_owner(tag_owner(r.links.clone()));
        }
    });
}

fn tag_owner(links: HashMap<String, Arc<BleKeys>>) -> lan::TagOwner {
    Arc::new(move |tag| {
        let now = u64::try_from(crate::toasts::now_ms() / 1000).unwrap_or(0);
        links.iter().find(|(_, l)| l.matches_mdns_tag(tag, now)).map(|(id, _)| id.clone())
    })
}

/// Where the active phone says it is: `(peer, host)`.
fn own_adverts(ctx: &Ctx) -> Vec<(String, String)> {
    let Some(peer) = active_peer(ctx) else { return Vec::new() };
    let mut all = ROSTER.with(|r| r.borrow().discovery.as_ref().map(lan::Discovery::phones).unwrap_or_default());
    all.remove(&peer).unwrap_or_default().into_iter().map(|e| (peer.clone(), e.host)).collect()
}

fn gained(before: &[(String, String)], now: &[(String, String)]) -> bool {
    now.iter().any(|a| !before.contains(a))
}

/// Asks the phones seen so far whether they are still there (a phone that left the network
/// would be listed as nearby for another two minutes).
pub fn recheck_phones() {
    ROSTER.with(|r| {
        if let Some(d) = r.borrow().discovery.as_ref() {
            d.recheck();
        }
    });
}

/// Dials again at once when the computer wakes up or its network changes.
fn watch_links(ctx: &Ctx) {
    let mut events = {
        let _runtime = ctx.hub.runtime().enter();
        network::watch()
    };
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let mut last = None;
        while let Some(ev) = events.recv().await {
            // Netlink also reports Wi-Fi scans and containers coming and going: only a change of
            // this computer's own addresses or gateway matters.
            let now = ctx
                .hub
                .run(async { tokio::task::spawn_blocking(|| (lan::local_ipv4s(), lan::default_gateway())).await.ok() })
                .await
                .flatten();
            let changed = now != last;
            last = now;
            if ev == LinkEvent::Resumed || changed {
                log::info!("{}: checking the connection now", if ev == LinkEvent::Resumed { "resumed" } else { "network changed" });
                recheck_phones();
                recompute_endpoints(&ctx);
                crate::behind_router::sweep(&ctx);
                ctx.hub.probe_now();
            }
        }
    });
}

/// Which other phone to offer while the active one is away: one on the cable, else the first one
/// nearby.
fn offer(d: &StateData) -> Option<&PhoneInfo> {
    let away = d.is_paired() && !d.is_active() && d.pairing == PairingActivity::Idle;
    // Disconnected by the user: that is a choice, not a phone that went away.
    if !away || (d.client_alive && d.session.state == ConnState::Disconnected) {
        return None;
    }
    // Only the ways the connection mode allows.
    let cable = |p: &PhoneInfo| p.on_cable && d.transport_mode != TransportMode::WifiOnly;
    let wifi = |p: &PhoneInfo| p.nearby && d.transport_mode != TransportMode::UsbOnly;
    // A phone that is still here is about to reconnect, or says why it does not.
    if d.active_phone().is_some_and(|p| cable(p) || wifi(p)) {
        return None;
    }
    d.other_phones().find(|p| cable(p)).or_else(|| d.other_phones().find(|p| wifi(p)))
}

/// Offers another paired phone when the active one stays away, or switches to it by itself when
/// the user asked for that in Settings.
fn offer_later(ctx: &Ctx) {
    if ctx.state.with(|d| d.is_active() || d.phones.len() < 2) {
        return;
    }
    let (ctx, gen) = (ctx.clone(), bump(&OFFER_GEN));
    glib::timeout_add_local_once(OFFER_AFTER, move || {
        if OFFER_GEN.with(Cell::get) != gen {
            return;
        }
        let Some(other) = ctx.state.with(|d| offer(d).cloned()) else { return };
        let first = ROSTER.with(|r| r.borrow_mut().auto_tried.insert(other.peer_id.clone()));
        if !first {
            return; // offered, or tried, since a phone was last connected
        }
        // Never ends anything on the phone in use without a question: then it is only offered.
        if ctx.settings.borrow().auto_switch_phone && crate::ui::phones::running(&ctx).is_empty() {
            let back = active_peer(&ctx);
            switch_to(&ctx, &other.peer_id);
            let (c, text) = (ctx.clone(), format!("Switched to {}", other.name));
            ctx.toasts.offer(&text, "Go back", 8, move || {
                if let Some(back) = &back {
                    crate::ui::phones::switch(&c, back);
                }
            });
        } else {
            let (c, peer) = (ctx.clone(), other.peer_id.clone());
            let where_ = if other.on_cable { "on the USB cable" } else { "nearby" };
            ctx.toasts.offer(&format!("{} is {where_}", other.name), "Switch", 10, move || crate::ui::phones::switch(&c, &peer));
        }
    });
}

/// Everything the dial list is built from, captured on the main thread.
#[derive(Debug, Clone, Default)]
struct EndpointInputs {
    paired: bool,
    mdns: Vec<EndpointCandidate>,
    reported: Vec<EndpointCandidate>,
    last_known: Option<String>,
    /// Where the other paired phones are: never offered this phone's key.
    others: Vec<String>,
    /// Addresses behind this computer's router(s), found on the network it is on now.
    hops: Vec<String>,
    /// What the phone said over Bluetooth.
    said: crate::by_bluetooth::Answer,
}

/// `order_endpoints` over mDNS answers, `sys.lan` hosts, the last known host and the gateway,
/// limited to directly connected subnets (F-19). Pure apart from the inputs (unit-tested).
fn order_dial_list(inp: &EndpointInputs, subnets: &[lan::LocalSubnet], gateway: Option<&str>) -> Vec<LanEndpoint> {
    let src = EndpointSources {
        is_paired: inp.paired,
        mdns: &inp.mdns,
        reported: &inp.reported,
        last_known_host: inp.last_known.as_deref(),
        gateway,
        default_port: COMPANION_PORT,
        other_phones: &inp.others,
    };
    let list = lan::order_endpoints(&src, subnets);
    // Found behind the router this computer still uses, so not remembered addresses of another network (F-19).
    let hops: &[String] = if inp.paired { &inp.hops } else { &[] };
    let list = upstream::append_hops(list, hops);
    // The phone's own word, but about the network this computer was on when it said so.
    let said = inp.said.endpoints.iter().filter(|_| inp.paired && inp.said.gateway.as_deref() == gateway).cloned();
    upstream::append_private(list, said)
        .into_iter()
        .filter(|e| e.host.parse::<std::net::IpAddr>().is_ok())
        .take(8)
        .map(|e| LanEndpoint { host: e.host, port: e.port })
        .collect()
}

/// Reads this computer's interfaces and gateway (blocking) and orders the dial list.
fn dial_list_now(inputs: &EndpointInputs) -> Vec<LanEndpoint> {
    let subnets = lan::local_ipv4s();
    let gateway = lan::default_gateway().map(|g| g.to_string());
    order_dial_list(inputs, &subnets, gateway.as_deref())
}

/// Where the other paired phones are: those that advertise themselves (`there`), and where each was seen last,
/// unless this phone was there last as well.
fn other_phones(s: &Settings, peer: &str, there: Vec<String>) -> Vec<String> {
    let own = s.lan_host_for_peer(peer);
    let mut out = there;
    for h in s.phones.iter().filter(|p| p.peer_id != peer).filter_map(|p| p.last_lan_host.as_deref()) {
        if Some(h) != own && !out.iter().any(|o| o == h) {
            out.push(h.to_owned());
        }
    }
    out
}

fn endpoint_inputs(ctx: &Ctx) -> EndpointInputs {
    let (peer, reported) = ctx.state.with(|d| {
        let reported = d
            .phone_lan
            .as_ref()
            .filter(|l| l.listening)
            .map(|l| l.hosts.iter().map(|h| EndpointCandidate::new(h.clone(), l.port)).collect())
            .unwrap_or_default();
        (d.paired_summary().map(|p| p.peer_id.clone()), reported)
    });
    let Some(peer) = peer else { return EndpointInputs::default() };
    let mut advertised = ROSTER.with(|r| r.borrow().discovery.as_ref().map(lan::Discovery::phones).unwrap_or_default());
    let mdns = advertised.remove(&peer).unwrap_or_default();
    let there = stored_ids().iter().filter_map(|id| advertised.remove(id)).flatten().map(|e| e.host).collect();
    let others = other_phones(&ctx.settings.borrow(), &peer, there);
    let last_known = ctx.settings.borrow().lan_host_for_peer(&peer).map(str::to_owned);
    let hops = crate::behind_router::hops(ctx, &peer, stored_ids().len() > 1);
    let said = crate::by_bluetooth::answer(&peer);
    EndpointInputs { paired: true, mdns, reported, last_known, others, hops, said }
}

/// Rebuilds the dial list off the main thread (interfaces, `/proc/net/route`) and pushes it when
/// it changed.
pub fn recompute_endpoints(ctx: &Ctx) {
    let gen = bump(&ENDPOINT_GEN);
    let generation = ctx.hub.generation();
    let inputs = endpoint_inputs(ctx);
    let ctx2 = ctx.clone();
    ctx.hub.spawn_blocking(
        move || dial_list_now(&inputs),
        move |list: Vec<LanEndpoint>| {
            if ENDPOINT_GEN.with(Cell::get) != gen || ctx2.hub.generation() != generation || !ctx2.hub.has_client() {
                return;
            }
            let hosts: Vec<String> = list.iter().map(|e| e.host.clone()).collect();
            if ctx2.state.with(|d| d.lan_hosts == hosts) && !list.is_empty() {
                return;
            }
            ctx2.hub.set_lan_endpoints(list);
            ctx2.state.update(Changes::SESSION, move |d| d.lan_hosts = hosts);
        },
    );
}

fn remember_lan_host(ctx: &Ctx, host: &str) {
    let Some(peer) = active_peer(ctx) else { return };
    let mut probe = ctx.settings.borrow().clone();
    if probe.update_lan_host(&peer, host) {
        ctx.update_settings(move |s| *s = probe);
    }
}

fn stop_latency() {
    bump(&LATENCY_GEN);
}

/// Pings right away and every 15 s while the session stays active; only the latency changes.
fn start_latency(ctx: &Ctx) {
    stop_latency();
    let gen = LATENCY_GEN.with(Cell::get);
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        loop {
            if LATENCY_GEN.with(Cell::get) != gen || !ctx.state.with(|d| d.is_active()) {
                break;
            }
            let r = ctx.hub.request(|c| async move { c.send_ping().await }).await;
            if LATENCY_GEN.with(Cell::get) != gen {
                break;
            }
            if let Ok(ms) = r {
                ctx.state.update(Changes::LATENCY, move |d| d.latency_ms = Some(ms));
            }
            glib::timeout_future(LATENCY_INTERVAL).await;
        }
    });
}

/// Quits. The client stops in `GApplication::shutdown` (`app.rs`), after everything that still
/// has to reach the phone: PC Mode puts its settings back over the client's own ADB bridge.
pub fn shutdown(ctx: &Ctx) {
    stop_latency();
    crate::shortcuts::shutdown();
    // The window may hold the app; quitting the application ends `run`.
    ctx.app.quit();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_mode_maps_both_ways() {
        for m in [TransportMode::Auto, TransportMode::UsbOnly, TransportMode::WifiOnly] {
            assert_eq!(mode_from_setting(mode_to_setting(m)), m);
        }
    }

    #[test]
    fn dial_list_orders_and_limits_to_connected_subnets() {
        use std::net::Ipv4Addr;
        let subnets = vec![lan::LocalSubnet {
            name: "wlan0".into(),
            ip: Ipv4Addr::new(192, 168, 43, 10),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
        }];
        let inp = EndpointInputs {
            paired: true,
            mdns: vec![EndpointCandidate::new("192.168.43.1", 27778)],
            reported: vec![EndpointCandidate::new("10.0.0.9", 27777)],
            last_known: Some("192.168.43.1".into()),
            others: Vec::new(),
            hops: Vec::new(),
            said: Default::default(),
        };
        let got = order_dial_list(&inp, &subnets, Some("192.168.43.1"));
        assert_eq!(got.first(), Some(&LanEndpoint { host: "192.168.43.1".into(), port: 27778 }));
        assert!(got.iter().all(|e| e.host != "10.0.0.9"), "not on a connected subnet");
        // The remembered address belongs to another paired phone now (new DHCP lease).
        let moved = EndpointInputs { mdns: Vec::new(), others: vec!["192.168.43.1".into()], ..inp.clone() };
        assert!(order_dial_list(&moved, &subnets, Some("192.168.43.1")).is_empty());
        let unpaired = EndpointInputs { paired: false, ..inp };
        assert!(order_dial_list(&unpaired, &subnets, None).is_empty());
    }

    #[test]
    fn other_phones_are_where_they_say_or_were_seen_last() {
        let mut s = settings_with(&["a", "b", "c"]);
        s.phone_entry("a").last_lan_host = Some("192.168.43.7".into());
        s.phone_entry("b").last_lan_host = Some("192.168.43.1".into());
        // mDNS often goes quiet on a hotspot: what was seen last counts as well.
        assert_eq!(other_phones(&s, "a", vec!["192.168.43.9".into()]), ["192.168.43.9", "192.168.43.1"]);
        // This phone was the hotspot itself the last time.
        s.phone_entry("a").last_lan_host = Some("192.168.43.1".into());
        assert!(other_phones(&s, "a", Vec::new()).is_empty());
        // One that says so now is there now.
        assert_eq!(other_phones(&s, "a", vec!["192.168.43.1".into()]), ["192.168.43.1"]);
    }

    fn settings_with(ids: &[&str]) -> Settings {
        let mut s = Settings::default();
        for id in ids {
            s.phone_entry(id).name = "V2437".into();
        }
        s
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn starts_with_the_active_phone_else_the_last_used_one() {
        let mut s = settings_with(&["a", "b", "c"]);
        assert_eq!(first_active(&s, &ids(&["a", "b"])).as_deref(), Some("a"), "never seen: the first");
        s.phone_entry("b").last_seen_ms = Some(5);
        assert_eq!(first_active(&s, &ids(&["a", "b"])).as_deref(), Some("b"));
        s.active_phone = Some("a".into());
        assert_eq!(first_active(&s, &ids(&["a", "b"])).as_deref(), Some("a"));
        // Its key is gone from the keyring.
        assert_eq!(first_active(&s, &ids(&["b", "c"])).as_deref(), Some("b"));
        assert_eq!(first_active(&s, &[]), None);
    }

    #[test]
    fn a_phone_whose_key_is_out_of_reach_stays_listed() {
        let mut s = settings_with(&["a", "b", "gone"]);
        s.unpair_pending = ids(&["gone"]);
        let stored = |p: &[&str], trouble| StoredPhones {
            phones: p.iter().map(|p| StoredPhone { peer_id: (*p).into(), name: "V2437".into(), last_lan_host: None }).collect(),
            unreadable: 0,
            trouble,
        };
        let known = |listed| {
            let (phones, no_key, trouble) = with_known(&s, listed);
            let mut no_key: Vec<String> = no_key.into_iter().collect();
            no_key.sort();
            (phones.iter().map(|p| p.peer_id.clone()).collect::<Vec<_>>(), no_key, trouble)
        };
        // The keyring isn't running: only a phone whose key is in a file can be read.
        assert_eq!(known(stored(&["b"], Some(KeyringTrouble::Away))), (ids(&["b", "a"]), ids(&["a"]), Some(KeyringTrouble::Away)));
        // Nothing is missing: no keyring is needed.
        assert_eq!(known(stored(&["a", "b"], Some(KeyringTrouble::Away))), (ids(&["a", "b"]), vec![], None));
        // KeePassXC with a locked database answers, but with nothing.
        assert_eq!(known(stored(&[], None)).2, Some(KeyringTrouble::NoKey));
        // Unpaired while the keyring was away: not listed, although its key is still there.
        assert_eq!(known(stored(&["a", "b", "gone"], None)), (ids(&["a", "b"]), vec![], None));
        let fresh = with_known(&Settings::default(), stored(&[], Some(KeyringTrouble::Away)));
        assert!(fresh.0.is_empty() && fresh.2.is_none(), "a new installation is simply not paired");
    }

    #[test]
    fn only_a_new_address_of_the_active_phone_is_worth_a_probe() {
        let at = |v: &[(&str, &str)]| v.iter().map(|(p, h)| ((*p).to_owned(), (*h).to_owned())).collect::<Vec<_>>();
        let home = at(&[("a", "10.0.0.2")]);
        assert!(gained(&[], &home));
        assert!(!gained(&home, &home), "said again");
        assert!(!gained(&home, &[]), "gone");
        assert!(gained(&home, &at(&[("a", "10.0.0.2"), ("a", "10.0.1.2")])));
        assert!(gained(&home, &at(&[("b", "10.0.0.2")])), "another phone is the active one now");
    }

    #[test]
    fn each_phone_keeps_its_own_pins_and_armed_port() {
        use crate::scrcpy_ui::prefs::WirelessPrefs;
        let mut s = settings_with(&["a", "b"]);
        s.extra.insert(crate::ui::apps::KEY_PINNED.into(), serde_json::json!(["one"]));
        s.extra.insert("other_page".into(), serde_json::json!("kept"));
        let armed = |no: &str| WirelessPrefs { armed_serial_no: Some(no.into()), armed_port: Some(50123), ..Default::default() };
        armed("SERIALA").write(&mut s.extra);
        // The first start of this build: what is there belongs to the phone there was.
        activate_in_settings(&mut s, "a");
        assert_eq!(WirelessPrefs::read(&s.extra), armed("SERIALA"));

        activate_in_settings(&mut s, "b");
        assert_eq!(s.active_phone.as_deref(), Some("b"));
        assert!(!s.extra.contains_key(crate::ui::apps::KEY_PINNED));
        assert_eq!(WirelessPrefs::read(&s.extra).armed_port, None, "b was never armed");
        assert_eq!(s.extra.get("other_page"), Some(&serde_json::json!("kept")));
        s.extra.insert(crate::ui::apps::KEY_PINNED.into(), serde_json::json!(["two"]));

        // It survives the file in between.
        let mut s = Settings::from_json(&serde_json::to_vec(&s).unwrap()).unwrap();
        activate_in_settings(&mut s, "a");
        assert_eq!(s.extra.get(crate::ui::apps::KEY_PINNED), Some(&serde_json::json!(["one"])));
        assert_eq!(WirelessPrefs::read(&s.extra), armed("SERIALA"));
        activate_in_settings(&mut s, "b");
        assert_eq!(s.extra.get(crate::ui::apps::KEY_PINNED), Some(&serde_json::json!(["two"])));
    }

    #[test]
    fn only_the_phone_that_was_allowed_controls_this_computer() {
        use crate::features::remote_pc::{remote_pc_allowed, write_remote_pc_allowed};
        let mut s = settings_with(&["a", "b"]);
        activate_in_settings(&mut s, "a");
        write_remote_pc_allowed(&mut s.extra, true);
        activate_in_settings(&mut s, "b");
        assert!(!remote_pc_allowed(&s.extra));
        activate_in_settings(&mut s, "a");
        assert!(remote_pc_allowed(&s.extra), "it was allowed before");
        // Unpaired: b takes over, and a paired again starts without it.
        activate_in_settings(&mut s, "b");
        s.forget_phone("a");
        activate_in_settings(&mut s, "a");
        assert!(!remote_pc_allowed(&s.extra));
    }

    #[test]
    fn a_phone_paired_again_is_recognised_or_asked_about() {
        let known = |peer: &str, name: &str| Known { peer: peer.into(), own_name: name.into(), label: "Mine".into(), ..Default::default() };
        let list = [known("a", "V2437"), known("b", "Pixel")];
        assert_eq!(same_phone(&list, "Fold", None, None), SamePhone::New);
        assert_eq!(same_phone(&list, "Fold", None, Some("a")), SamePhone::New, "started from a, another phone scanned");
        let ask = |peer: &str| SamePhone::Ask { peer: peer.into(), name: "Mine".into() };
        assert_eq!(same_phone(&list, "V2437", None, Some("a")), ask("a"), "another phone of this model may have scanned it");
        assert_eq!(same_phone(&list, " v2437", None, None), ask("a"));
        // It refuses the old key: likely the one, but another phone of the same model may just
        // have answered at its last address. Its key must not go without a question.
        let dead = [known("b", "V2437"), Known { rejected: true, ..known("a", "V2437") }, known("c", "V2437")];
        assert_eq!(same_phone(&dead, "V2437", None, None), ask("a"));
        assert_eq!(same_phone(&dead, "V2437", None, Some("c")), ask("c"));
        assert_eq!(same_phone(&dead, "V2437", Some("S9"), None), ask("a"));
        // The cable settles it both ways.
        let wired = [Known { serial: Some("S1".into()), ..known("a", "V2437") }];
        assert_eq!(same_phone(&wired, "Renamed", Some("S1"), None), SamePhone::Replaces("a".into()));
        assert_eq!(same_phone(&wired, "V2437", Some("S2"), None), SamePhone::New);
    }

    #[test]
    fn the_list_tells_two_phones_of_one_model_apart() {
        let mut s = settings_with(&["a", "b"]);
        let stored: Vec<StoredPhone> =
            ["a", "b"].map(|id| StoredPhone { peer_id: id.into(), name: "V2437".into(), last_lan_host: None }).into();
        s.phone_entry("b").usb_serial = Some("S1".into());
        let nearby = lan::Advertised::from([("a".to_owned(), vec![EndpointCandidate::new("10.0.0.2", 27777)])]);
        let battery = HashMap::from([("a".to_owned(), (61, false))]);
        let l = phone_list(&stored, &s, &nearby, Some("S1"), &battery, &HashSet::new());
        assert_eq!((l[0].name.as_str(), l[0].nearby, l[0].on_cable, l[0].battery), ("V2437", true, false, Some((61, false))));
        assert_eq!((l[1].name.as_str(), l[1].nearby, l[1].on_cable, l[1].battery), ("V2437 (2)", false, true, None));
        s.phone_entry("b").nickname = Some("Work".into());
        let l = phone_list(&stored, &s, &nearby, None, &battery, &HashSet::new());
        assert_eq!((l[1].name.as_str(), l[1].model.as_deref(), l[1].on_cable), ("Work", Some("V2437"), false));
    }

    /// `BleKeys::mdns_tag` of the key `[7; 32]` for the current quarter of an hour, as the phone sends it.
    fn tag_now(key: u8) -> String {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        BleKeys::derive(&[key; 32]).unwrap().mdns_tag(conduit_protocol::ble::ble_slot(now))
    }

    #[test]
    fn a_tag_belongs_to_the_phone_whose_key_made_it() {
        let links = [("a", 7u8), ("b", 8)].map(|(id, k)| (id.to_owned(), link_of(&[k; 32]).unwrap()));
        let owner = tag_owner(links.into());
        assert_eq!(owner(&tag_now(7)).as_deref(), Some("a"));
        assert_eq!(owner(&tag_now(8)).as_deref(), Some("b"));
        assert_eq!(owner(&tag_now(9)), None, "a stranger's phone");
        assert!(link_of(&[1; 5]).is_none());
    }

    #[test]
    fn a_phone_that_is_plugged_in_only_takes_over_when_none_else_is_in_use() {
        let replaces = |p: &str| SamePhone::Replaces(p.into());
        assert!(takes_over(None, "new", &SamePhone::New));
        assert!(!takes_over(Some("a"), "new", &SamePhone::New));
        assert!(takes_over(Some("a"), "new", &replaces("a")), "the phone in use was paired again");
        assert!(!takes_over(Some("a"), "new", &replaces("b")));
        assert!(!takes_over(Some("a"), "new", &SamePhone::Ask { peer: "a".into(), name: "V2437".into() }));
    }

    #[test]
    fn what_the_phone_said_over_bluetooth_counts_on_that_network_only() {
        let subnets = [lan::LocalSubnet { name: "wlan0".into(), ip: "192.168.0.5".parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() }];
        let at = |h: &str| EndpointCandidate::new(h, 27777);
        let said = crate::by_bluetooth::Answer { endpoints: vec![at("10.20.30.40"), at("8.8.8.8")], gateway: Some("192.168.0.1".into()) };
        let inp = EndpointInputs { paired: true, said, ..Default::default() };
        let hosts = |i: &EndpointInputs, gw: &str| order_dial_list(i, &subnets, Some(gw)).into_iter().map(|e| e.host).collect::<Vec<_>>();
        assert_eq!(hosts(&inp, "192.168.0.1").last().map(String::as_str), Some("10.20.30.40"), "another subnet is fine, the internet isn't");
        assert!(!hosts(&inp, "192.168.7.1").contains(&"10.20.30.40".to_owned()));
        assert!(!hosts(&EndpointInputs { paired: false, ..inp }, "192.168.0.1").contains(&"10.20.30.40".to_owned()));
    }

    #[test]
    fn hops_behind_the_router_come_last_and_only_while_paired() {
        let subnets = [lan::LocalSubnet { name: "wlan0".into(), ip: "192.168.0.7".parse().unwrap(), netmask: "255.255.255.0".parse().unwrap() }];
        let mut inp = EndpointInputs { paired: true, last_known: Some("10.20.40.50".into()), hops: vec!["10.20.30.40".into()], ..Default::default() };
        let hosts = |i: &EndpointInputs| order_dial_list(i, &subnets, Some("192.168.0.1")).into_iter().map(|e| e.host).collect::<Vec<_>>();
        assert_eq!(hosts(&inp), ["192.168.0.1", "10.20.30.40"]);
        inp.paired = false;
        assert!(hosts(&inp).is_empty());
    }

    #[test]
    fn usb_serials_of_other_phones_are_foreign() {
        let mut s = settings_with(&["a", "b", "c"]);
        s.phone_entry("a").usb_serial = Some("S1".into());
        s.phone_entry("b").usb_serial = Some("S2".into());
        // Never a TCP serial, whatever the settings file says.
        s.phone_entry("c").usb_serial = Some("10.0.0.2:5555".into());
        let p = usb_policy(&s, "a", &ids(&["a", "b", "c"]));
        assert_eq!((p.known.as_deref(), p.strict), (Some("S1"), true));
        assert_eq!(p.foreign, HashSet::from(["S2".to_owned()]));
        assert_eq!(usb_policy(&s, "c", &ids(&["c"])), UsbPolicy::default());
    }

    #[test]
    fn another_phone_is_offered_only_when_the_active_one_is_away() {
        let phone = |id: &str| PhoneInfo { peer_id: id.into(), name: id.into(), ..Default::default() };
        let mut d = StateData {
            paired: Some(Some(PairedSummary { peer_id: "a".into(), name: String::new(), last_lan_host: None })),
            phones: vec![phone("a"), phone("b"), phone("c")],
            client_alive: true,
            ..Default::default()
        };
        d.session.state = ConnState::Reconnecting;
        let offered = |d: &StateData| offer(d).map(|p| p.peer_id.clone());
        assert_eq!(offered(&d), None, "nobody is nearby");
        d.phones[1].nearby = true;
        assert_eq!(offered(&d).as_deref(), Some("b"));
        d.phones[2].on_cable = true;
        assert_eq!(offered(&d).as_deref(), Some("c"), "the cable first");
        d.phones[0].nearby = true;
        assert_eq!(offered(&d), None, "it is about to reconnect");
        d.transport_mode = TransportMode::UsbOnly;
        assert_eq!(offered(&d).as_deref(), Some("c"), "not by cable, and nothing else is allowed");
        d.phones[2].on_cable = false;
        assert_eq!(offered(&d), None, "b is only on the Wi-Fi");
        d.phones[2].on_cable = true;
        d.phones[0].nearby = false;
        d.transport_mode = TransportMode::WifiOnly;
        assert_eq!(offered(&d).as_deref(), Some("b"), "c is only on the cable");
        d.transport_mode = TransportMode::Auto;
        d.session.state = ConnState::Disconnected;
        assert_eq!(offered(&d), None, "the user disconnected");
        d.session.state = ConnState::Active;
        assert_eq!(offered(&d), None);
    }

    #[test]
    fn reset_session_keeps_environment_facts() {
        let mut d = StateData { transport_mode: TransportMode::WifiOnly, tray_active: true, latency_ms: Some(3), ..Default::default() };
        d.lan_hosts.push("10.0.0.2".into());
        d.phones.push(PhoneInfo::default());
        d.had_session = true;
        reset_session(&mut d);
        assert_eq!(d.phones.len(), 1);
        assert!(!d.had_session, "the next phone was not connected yet");
        assert_eq!(d.transport_mode, TransportMode::WifiOnly);
        assert!(d.tray_active);
        assert_eq!(d.latency_ms, None);
        assert!(d.lan_hosts.is_empty());
    }
}
