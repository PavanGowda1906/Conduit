//! Wireless scrcpy over the encrypted ADB bridge (port of WirelessScrcpyController.swift).
//!
//! Arming needs adb on the phone once: over the USB cable, or cable-free through the phone's own
//! Android 11+ Wireless debugging entry when it is in `adb devices` and proves to be the paired
//! phone (same LAN address as the authenticated tunnel, or an mDNS name with the armed
//! `ro.serialno`). The phone's switch goes on, `ro.serialno` is read, adbd moves to
//! port 5555 with `adb tcpip` (skipped when it already listens there, for Shizuku or an earlier
//! arm) and the phone is told that port. Off the cable, on Wi-Fi, the core's
//! loopback proxy starts, `adb connect 127.0.0.1:<port>` runs, and the device is used only once
//! `ro.serialno` matches the armed phone. Disarming stops the phone's forwarding and leaves 5555
//! open; only a port that an older build armed is closed (`adb usb`).
//!
//! It arms itself (rules: [`conduit_scrcpy::wireless::auto`]): once per plug-in, and with no cable after the
//! phone restarted, on the port adbd kept or through the phone's Wireless debugging, found by its serial number
//! on this network. Not after the user turned the switch off or pressed Disarm.
//!
//! Every `adb connect` made here is `adb disconnect`-ed on stop, mismatch, disarm and quit; a
//! serial left behind by a crash is removed at the next start. The verified serial is published to
//! the core (`set_adb_bridge_serial`) for cable-free clipboard sync and cleared before every
//! disconnect. Route priority for sessions is USB, then this bridge (see `scrcpy_ui::pick_target`).
//!
//! The bridge's proxy dials the phone on its own encrypted sessions, independent of the control
//! tunnel, so a short control-tunnel reconnect (Wi-Fi blip) keeps the bridge and any running
//! scrcpy window for [`BRIDGE_HOLD`] instead of tearing them down at once.

use super::prefs::{self, WirelessPrefs};
use super::Scrcpy;
use crate::ui::Ctx;
use conduit_adb::{Adb, Serial};
use conduit_ffi::{AdbBridgeInfo, AdbBridgeListener, AdbBridgeSubscription, ConduitClient, ConduitError};
use conduit_platform::lan;
use conduit_scrcpy::wireless::auto::{self, Situation};
use conduit_scrcpy::wireless::{self as wl, ArmPlan, ConnectResult, IdleAutoDisarm, PortAfterDisarm};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a live bridge outlives a control-tunnel outage (same phone, no cable).
pub const BRIDGE_HOLD: Duration = Duration::from_secs(45);

/// The one operation in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Enabling,
    Arming,
    Connecting,
    Disarming,
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Op::Enabling => "Turning on…",
            Op::Arming => "Arming…",
            Op::Connecting => "Connecting…",
            Op::Disarming => "Disarming…",
        }
    }
}

/// Inputs of the status texts, so they can be tested without GTK.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusInputs {
    pub busy: Option<Op>,
    pub tunnel_active: bool,
    pub supported: bool,
    pub peer_known: bool,
    pub enabled: bool,
    pub armed_port: Option<u16>,
    pub bridge_ready: bool,
    pub usb_attached: bool,
    /// This computer armed a port before (saved).
    pub remembered_port: bool,
    /// That port is an older build's own, not the shared 5555: disarming closes it.
    pub port_is_ours: bool,
    /// The paired phone's Wireless debugging entry is in `adb devices`: arming works without the cable.
    pub wifi_adb: bool,
    pub on_wifi: bool,
    /// Armed from here before, so its Wireless debugging can be found and checked by its serial number.
    pub known_phone: bool,
    /// The user turned the switch off here.
    pub switched_off: bool,
    /// The user pressed Disarm: nothing arms by itself until they arm again.
    pub user_disarmed: bool,
    /// Android 9 and 10 have no Wireless debugging: after a restart only the cable arms them.
    pub cable_only: bool,
}

impl StatusInputs {
    pub fn is_armed(&self) -> bool {
        self.armed_port.is_some()
    }

    /// The phone restarted (adbd's TCP port does not survive a reboot) or adb was reset.
    pub fn needs_rearm(&self) -> bool {
        self.tunnel_active && self.supported && self.enabled && !self.is_armed() && self.remembered_port
    }

    /// The phone forwards nothing, but adbd may still listen on the port this computer armed.
    pub fn port_may_be_open(&self) -> bool {
        !self.is_armed() && !self.enabled && self.remembered_port && self.port_is_ours
    }

    pub fn can_toggle(&self) -> bool {
        self.tunnel_active && self.supported && self.busy.is_none()
    }

    /// adb reaches the phone without the bridge right now: the cable, or Wireless debugging.
    fn adb_reachable(&self) -> bool {
        self.usb_attached || self.wifi_adb
    }

    /// Arming would run through Wireless debugging (no cable).
    pub fn arms_over_wifi(&self) -> bool {
        let found = self.on_wifi && self.known_phone && (!self.cable_only || (self.user_disarmed && !self.needs_rearm()));
        !self.usb_attached && (self.wifi_adb || found)
    }

    pub fn can_arm(&self) -> bool {
        self.can_toggle() && (self.usb_attached || (self.arms_over_wifi() && !self.bridge_ready))
    }

    pub fn can_disarm(&self) -> bool {
        self.can_toggle() && (self.is_armed() || (self.port_may_be_open() && self.adb_reachable()))
    }

    /// The Arm button's text.
    pub fn arm_label(&self) -> &'static str {
        match (self.needs_rearm(), self.arms_over_wifi()) {
            (true, true) => "Re-arm over Wi-Fi",
            (true, false) => "Re-arm via USB",
            (false, true) => "Arm over Wi-Fi",
            (false, false) => "Arm via USB",
        }
    }

    /// Why Arm is unavailable, for its tooltip.
    pub fn arm_tooltip(&self) -> Option<&'static str> {
        (!self.usb_attached && !self.arms_over_wifi()).then_some("Plug the phone in once")
    }

    pub fn label(&self) -> String {
        if let Some(b) = self.busy {
            return b.label().into();
        }
        if self.bridge_ready && !self.tunnel_active {
            // The bridge outlives a short control-tunnel reconnect (BRIDGE_HOLD).
            return "Connected · encrypted".into();
        }
        if !self.tunnel_active {
            return "Phone offline".into();
        }
        if !self.supported {
            return if self.peer_known { "Update phone app" } else { "Checking phone…" }.into();
        }
        if self.bridge_ready {
            return "Connected · encrypted".into();
        }
        if !self.enabled {
            return if self.port_may_be_open() { "Off on phone" } else { "Off" }.into();
        }
        if let Some(p) = self.armed_port {
            return format!("Armed · port {p}");
        }
        if self.needs_rearm() {
            return if self.usb_attached || self.arms_over_wifi() { "Ready to re-arm" } else { "Re-arm needed" }.into();
        }
        if self.usb_attached || self.arms_over_wifi() { "Ready to arm" } else { "Needs cable once" }.into()
    }

    pub fn detail(&self) -> &'static str {
        if self.bridge_ready && !self.tunnel_active {
            return "The phone's control link is reconnecting; scrcpy keeps running through the encrypted bridge.";
        }
        if !self.tunnel_active {
            return "Connect your phone to set up Wireless scrcpy.";
        }
        if !self.supported {
            return if self.peer_known {
                "Update Conduit on the phone to use stock scrcpy over Wi-Fi."
            } else {
                "Waiting for the phone to say hello…"
            };
        }
        if self.bridge_ready {
            return "Mirror, PC Mode, App Windows and Camera run through the encrypted bridge.";
        }
        if !self.enabled {
            if self.port_may_be_open() {
                return if self.adb_reachable() {
                    "Turned off on the phone. Use Disarm to close the phone's adb port now."
                } else {
                    "Turned off on the phone. Its adb port stays open until you plug in and disarm, or the phone restarts."
                };
            }
            return if self.known_phone && !self.cable_only {
                "Stock scrcpy over Wi-Fi, end-to-end encrypted. Turn it on and it arms over Wireless debugging, or with the cable."
            } else {
                "Stock scrcpy over Wi-Fi, end-to-end encrypted. Plug the phone in once and it arms by itself."
            };
        }
        if self.needs_rearm() {
            return if self.usb_attached {
                "The phone restarted, so its adb port closed. Re-arming over USB…"
            } else if self.cable_only {
                "The phone restarted, so its adb port closed. Plug it in for a few seconds to arm it again."
            } else {
                "The phone restarted, so its adb port closed. Conduit re-arms it over Wireless debugging once the phone is on Wi-Fi, or plug it in for a few seconds."
            };
        }
        if self.is_armed() {
            return if self.usb_attached {
                "Armed. Unplug the cable and scrcpy continues over encrypted Wi-Fi."
            } else {
                "Armed. Waiting for the phone on Wi-Fi…"
            };
        }
        if self.user_disarmed {
            return if self.usb_attached {
                "Disarmed. Press Arm to turn it on again."
            } else if self.arms_over_wifi() && self.cable_only {
                "Disarmed. Press Arm to turn it on again, no cable needed."
            } else if self.arms_over_wifi() {
                "Disarmed. Press Arm to turn it on again over Wireless debugging, no cable needed."
            } else {
                "Disarmed. Plug the phone in to turn it on again."
            };
        }
        if self.usb_attached {
            "Plugged in: arming by itself…"
        } else if self.arms_over_wifi() {
            "Arms over Wireless debugging on this network, no cable needed. Keep Wireless debugging on (with \"Always allow on this network\") in the phone's Developer options."
        } else {
            "Plug the phone in once and it arms by itself, on port 5555 shared with Shizuku."
        }
    }

    /// Why Mirror, PC Mode, App windows and Camera don't run without a cable right now, and what brings them back.
    pub fn route_hint(&self) -> &'static str {
        if matches!(self.busy, Some(Op::Arming | Op::Connecting | Op::Enabling)) {
            return "Turning on scrcpy over Wi-Fi…";
        }
        if !self.tunnel_active {
            return "Connect your phone first";
        }
        if !self.supported {
            return if self.peer_known { "Update Conduit on the phone to use scrcpy over Wi-Fi" } else { "Waiting for the phone…" };
        }
        if !self.enabled {
            return if self.switched_off || self.arms_over_wifi() {
                "Turn on Wireless scrcpy in Settings"
            } else {
                "Plug the phone in once to turn on scrcpy over Wi-Fi"
            };
        }
        if self.is_armed() {
            return "Connecting scrcpy over the encrypted link…";
        }
        if self.arms_over_wifi() {
            return if self.user_disarmed && !self.needs_rearm() {
                "Disarmed: press Arm in Settings to turn scrcpy on over Wi-Fi"
            } else {
                "Arming over Wireless debugging: keep it on in the phone's Developer options"
            };
        }
        if self.needs_rearm() {
            "Your phone restarted: plug it in for a few seconds to turn scrcpy back on"
        } else {
            "Plug the phone in once to turn on scrcpy over Wi-Fi"
        }
    }
}

/// Whether the bridge should be up: on Wi-Fi (no cable), the phone armed by this computer.
pub fn bridge_wanted(
    tunnel_active: bool,
    on_wifi: bool,
    usb_attached: bool,
    info: &AdbBridgeInfo,
    armed_serial_known: bool,
) -> bool {
    tunnel_active && on_wifi && !usb_attached && info.supported && info.enabled && info.armed_port.is_some() && armed_serial_known
}

/// Whether a live bridge stays up. While wanted it must still point at the tunnel's Wi-Fi host.
/// Otherwise it is held only through a short control-tunnel outage ([`BRIDGE_HOLD`]): the cable
/// is still out and the phone's last known status is still on and armed.
pub fn bridge_kept(
    wanted: bool,
    same_host: bool,
    tunnel_active: bool,
    usb_attached: bool,
    info: &AdbBridgeInfo,
    lost_for: Option<Duration>,
) -> bool {
    if wanted {
        return same_host;
    }
    !tunnel_active
        && !usb_attached
        && info.enabled
        && info.armed_port.is_some()
        && lost_for.is_some_and(|d| d < BRIDGE_HOLD)
}

/// User-facing text for a core error from the bridge calls.
pub fn message(e: &ConduitError) -> String {
    match e {
        ConduitError::NotConnected => "The phone isn't connected.".into(),
        ConduitError::Timeout => "The phone didn't answer in time.".into(),
        ConduitError::Remote { status: 409 } => {
            "Wireless scrcpy is turned off on the phone. Turn it on in the Conduit app on the phone.".into()
        }
        ConduitError::Remote { status: 404 } => "Update Conduit on the phone to use Wireless scrcpy.".into(),
        ConduitError::Remote { status: 503 } => "Wireless scrcpy isn't available on the phone.".into(),
        ConduitError::Remote { status } => format!("The phone answered with status {status}."),
        ConduitError::InvalidArgument { reason } => format!("Invalid setting: {reason}."),
        other => format!("Wireless scrcpy failed: {other}"),
    }
}

/// Forwards bridge status from the core's feed thread to the main loop.
struct Forward(async_channel::Sender<AdbBridgeInfo>);

impl AdbBridgeListener for Forward {
    fn on_adb_bridge(&self, info: AdbBridgeInfo) {
        let _ = self.0.try_send(info);
    }
}

/// An operation was overtaken by a switch to another phone; nobody reads this for long.
const OTHER_PHONE: &str = "Conduit switched to another phone.";

/// Why the bridge isn't up. Only a connection nobody answered says something about the phone's port.
#[derive(Debug, PartialEq, Eq)]
enum NoBridge {
    /// The phone is there, but adbd didn't answer on the port, or another device did.
    PortClosed(String),
    /// The link dropped, the phone refused, the phones were switched, …
    Other(String),
}

impl NoBridge {
    fn text(self) -> String {
        match self {
            NoBridge::PortClosed(t) | NoBridge::Other(t) => t,
        }
    }

    /// The same, in the words of an arm that relied on the port being open already.
    fn while_arming(self, closed: &str) -> String {
        match self {
            NoBridge::PortClosed(_) => closed.into(),
            NoBridge::Other(t) => t,
        }
    }
}

impl From<String> for NoBridge {
    fn from(t: String) -> Self {
        NoBridge::Other(t)
    }
}

impl From<&str> for NoBridge {
    fn from(t: &str) -> Self {
        NoBridge::Other(t.into())
    }
}

const NO_INFO: AdbBridgeInfo = AdbBridgeInfo { supported: false, enabled: false, armed_port: None };

pub struct Wireless {
    ctx: Ctx,
    owner: Weak<Scrcpy>,
    me: Weak<Wireless>,
    info: Cell<AdbBridgeInfo>,
    bridge: RefCell<Option<Serial>>,
    busy: Cell<Option<Op>>,
    last_error: RefCell<Option<String>>,
    notice: RefCell<Option<String>>,
    tunnel_active: Cell<bool>,
    wifi_host: RefCell<Option<String>>,
    usb: RefCell<Option<Serial>>,
    /// The paired phone's Wireless debugging entry, for cable-free arming.
    wifi_adb: RefCell<Option<Serial>>,
    scan_running: Cell<bool>,
    /// When the control tunnel went down (bridge hold).
    lost_at: Cell<Option<Instant>>,
    /// A teardown is queued or running.
    tearing: Cell<bool>,
    peer_known: Cell<bool>,
    connected_host: RefCell<Option<String>>,
    retry_after: Cell<Option<Instant>>,
    last_activity: Cell<Instant>,
    health_failures: Cell<u32>,
    health_running: Cell<bool>,
    client: RefCell<Option<Arc<ConduitClient>>>,
    subscription: RefCell<Option<Arc<AdbBridgeSubscription>>>,
    sub_gen: Cell<u64>,
    prefs: RefCell<WirelessPrefs>,
    /// The phones are being switched: nothing may reach for the one that is left.
    leaving: Cell<bool>,
    /// The cable was already used for arming, this plug-in.
    plug_tried: RefCell<Option<Serial>>,
    /// Arming by itself found a window of the phone open and goes on once none is.
    arms_once_closed: Cell<bool>,
    /// The kept port was already tried on this connection.
    kept_port_tried: Cell<bool>,
    search: Cell<Search>,
    /// Bridge connects that failed in a row while armed.
    bridge_failures: Cell<u32>,
}

/// The search for the phone's Wireless debugging.
#[derive(Clone, Copy, Default)]
struct Search {
    running: bool,
    /// Searches in a row that found nothing.
    misses: u32,
    /// Not before.
    next: Option<Instant>,
}

impl Wireless {
    pub fn new(ctx: &Ctx, owner: Weak<Scrcpy>) -> Rc<Wireless> {
        let saved = WirelessPrefs::read(&ctx.settings.borrow().extra);
        Rc::new_cyclic(|me| Wireless {
            ctx: ctx.clone(),
            owner,
            me: me.clone(),
            info: Cell::new(NO_INFO),
            bridge: RefCell::new(None),
            busy: Cell::new(None),
            last_error: RefCell::new(None),
            notice: RefCell::new(None),
            tunnel_active: Cell::new(false),
            wifi_host: RefCell::new(None),
            usb: RefCell::new(None),
            wifi_adb: RefCell::new(None),
            scan_running: Cell::new(false),
            lost_at: Cell::new(None),
            tearing: Cell::new(false),
            peer_known: Cell::new(false),
            connected_host: RefCell::new(None),
            retry_after: Cell::new(None),
            last_activity: Cell::new(Instant::now()),
            health_failures: Cell::new(0),
            health_running: Cell::new(false),
            client: RefCell::new(None),
            subscription: RefCell::new(None),
            sub_gen: Cell::new(0),
            prefs: RefCell::new(saved),
            leaving: Cell::new(false),
            plug_tried: RefCell::new(None),
            arms_once_closed: Cell::new(false),
            kept_port_tried: Cell::new(false),
            search: Cell::default(),
            bridge_failures: Cell::new(0),
        })
    }

    fn rc(&self) -> Option<Rc<Wireless>> {
        self.me.upgrade()
    }

    fn emit(&self) {
        if let Some(o) = self.owner.upgrade() {
            o.changed.emit();
        }
    }

    // ---- State for the UI and routing -------------------------------------------------------

    /// `127.0.0.1:<port>` once connected and verified.
    pub fn bridge_serial(&self) -> Option<Serial> {
        self.bridge.borrow().clone()
    }

    pub fn status(&self) -> StatusInputs {
        let info = self.info.get();
        StatusInputs {
            busy: self.busy.get(),
            tunnel_active: self.tunnel_active.get(),
            supported: info.supported,
            peer_known: self.peer_known.get(),
            enabled: info.enabled,
            armed_port: info.armed_port,
            bridge_ready: self.bridge.borrow().is_some(),
            usb_attached: self.usb.borrow().is_some(),
            remembered_port: self.prefs.borrow().armed_port.is_some(),
            port_is_ours: self.prefs.borrow().armed_port.is_some_and(wl::disarm_closes_port),
            wifi_adb: self.wifi_adb.borrow().is_some(),
            on_wifi: self.wifi_host.borrow().is_some(),
            known_phone: self.prefs.borrow().armed_serial_no.is_some(),
            switched_off: self.prefs.borrow().switched_off,
            user_disarmed: self.prefs.borrow().user_disarmed,
            cable_only: self.ctx.state.with(|d| d.session.peer.as_ref().is_some_and(|p| p.sdk_int < 30)),
        }
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.borrow().clone()
    }

    pub fn notice(&self) -> Option<String> {
        self.notice.borrow().clone()
    }

    pub fn idle_auto_disarm(&self) -> IdleAutoDisarm {
        self.prefs.borrow().idle
    }

    pub fn set_idle_auto_disarm(&self, v: IdleAutoDisarm) {
        if self.prefs.borrow().idle == v {
            return;
        }
        self.prefs.borrow_mut().idle = v;
        self.last_activity.set(Instant::now());
        self.save_prefs();
        self.emit();
    }

    /// Changes what is remembered, and saves it.
    fn remember(&self, f: impl FnOnce(&mut WirelessPrefs)) {
        let before = self.prefs.borrow().clone();
        f(&mut self.prefs.borrow_mut());
        if before != *self.prefs.borrow() {
            self.save_prefs();
        }
    }

    fn save_prefs(&self) {
        let p = self.prefs.borrow().clone();
        self.ctx.update_settings(move |s| p.write(&mut s.extra));
    }

    // ---- Inputs -----------------------------------------------------------------------------

    pub fn client_changed(&self, alive: bool) {
        if alive {
            if let Some(c) = self.ctx.hub.client() {
                self.attach(c);
            }
        } else {
            self.detach();
        }
    }

    fn attach(&self, new: Arc<ConduitClient>) {
        let old = self.client.borrow().clone();
        if let Some(old) = old.as_ref().filter(|o| !Arc::ptr_eq(o, &new)) {
            if self.bridge.borrow().is_some() {
                // The old client's proxy dies with it; drop the adb entry it leaves behind (F-25).
                if let Some(me) = self.rc() {
                    let old = Arc::clone(old);
                    glib::spawn_future_local(async move { me.teardown(Some(old)).await });
                }
            }
        }
        if let Some(s) = self.subscription.borrow_mut().take() {
            s.cancel();
        }
        let gen = self.sub_gen.get().wrapping_add(1);
        self.sub_gen.set(gen);
        let (tx, rx) = async_channel::unbounded();
        let sub = new.subscribe_adb_bridge(Arc::new(Forward(tx)));
        *self.subscription.borrow_mut() = Some(sub);
        self.leaving.set(false);
        let replaced = self.client.borrow_mut().replace(new);
        self.drop_off_main(replaced);
        let weak = self.me.clone();
        glib::spawn_future_local(async move {
            while let Ok(info) = rx.recv().await {
                let Some(w) = weak.upgrade() else { return };
                if w.sub_gen.get() != gen {
                    return;
                }
                w.received(info);
            }
        });
    }

    /// The client was shut down: its bridge died with it. `bridge` stays set so the next attach
    /// still removes the adb entry it left behind.
    fn detach(&self) {
        if let Some(s) = self.subscription.borrow_mut().take() {
            s.cancel();
        }
        self.sub_gen.set(self.sub_gen.get().wrapping_add(1));
        let old = self.client.borrow_mut().take();
        self.drop_off_main(old);
        self.info.set(NO_INFO);
        self.emit();
    }

    /// Tunnel state: `wifi_host` is `None` unless the tunnel runs over Wi-Fi.
    pub fn update(&self, tunnel_active: bool, wifi_host: Option<String>, usb: Option<Serial>, peer_known: bool) {
        let changed = tunnel_active != self.tunnel_active.get()
            || wifi_host != *self.wifi_host.borrow()
            || usb != *self.usb.borrow()
            || peer_known != self.peer_known.get();
        if tunnel_active {
            self.lost_at.set(None);
        } else if self.tunnel_active.get() && self.lost_at.get().is_none() {
            self.lost_at.set(Some(Instant::now()));
        }
        self.tunnel_active.set(tunnel_active);
        self.peer_known.set(peer_known);
        *self.wifi_host.borrow_mut() = wifi_host;
        *self.usb.borrow_mut() = usb;
        let tried = self.plug_tried.take();
        self.plug_tried.replace(auto::plug_guard(tried, self.usb.borrow().is_some(), self.busy.get().is_some()));
        if !tunnel_active {
            // A new connection (after a phone restart, say) tries everything again right away.
            self.kept_port_tried.set(false);
            self.search.set(Search { running: self.search.get().running, ..Search::default() });
        }
        if changed {
            if let Some(c) = self.client.borrow().as_ref() {
                self.info.set(c.adb_bridge_info());
            }
            self.emit();
        }
        self.reconcile();
        if changed {
            self.refresh_wifi_adb();
        }
    }

    /// Any open scrcpy window counts as activity for idle auto-disarm.
    pub fn scrcpy_activity(&self, active: bool) {
        if active {
            self.last_activity.set(Instant::now());
        }
    }

    fn received(&self, info: AdbBridgeInfo) {
        if info == self.info.get() {
            return;
        }
        self.info.set(info);
        self.reconcile();
        self.emit();
    }

    // ---- Actions ----------------------------------------------------------------------------

    /// The switch: on turns on the phone side, then arms when plugged in; off disarms.
    pub fn set_enabled(&self, on: bool) {
        let Some(me) = self.rc() else { return };
        self.remember(|p| p.switched_off = !on);
        if !on {
            return self.disarm(true);
        }
        self.remember(|p| p.user_disarmed = false);
        let generation = self.ctx.hub.generation();
        glib::spawn_future_local(async move {
            let ok = me
                .clone()
                .perform(Op::Enabling, false, |w, c| async move {
                    let info = w.call(async move { c.adb_bridge_set_enabled(true).await }).await.map_err(|e| message(&e))?;
                    w.info.set(info);
                    w.last_activity.set(Instant::now());
                    Ok(())
                })
                .await;
            let same_phone = me.ctx.hub.generation() == generation;
            if ok && same_phone {
                me.arm();
            }
        });
    }

    /// Arm Wireless scrcpy: via USB when plugged in, otherwise over Wireless debugging.
    pub fn arm(&self) {
        let Some(me) = self.rc() else { return };
        if !self.status().can_arm() {
            return;
        }
        self.remember(|p| p.user_disarmed = false);
        let usb = self.usb.borrow().clone();
        let next = Some(Instant::now() + Duration::from_secs(60));
        self.search.set(Search { running: self.search.get().running, misses: 0, next });
        glib::spawn_future_local(async move {
            me.clone()
                .perform(Op::Arming, false, |w, c| async move {
                    match usb {
                        Some(usb) => w.arm_through(c, usb, false, false).await,
                        None => w.arm_over_wifi(c).await,
                    }
                })
                .await;
        });
    }

    /// Arms by itself when the situation asks for it. True when it started something.
    fn arm_by_itself(&self) -> bool {
        let (Some(me), None, false) = (self.rc(), self.busy.get(), self.leaving.get()) else { return false };
        if self.arms_once_closed.get() && !self.window_open() {
            self.arms_once_closed.set(false);
            self.plug_tried.replace(None);
        }
        let (info, p) = (self.info.get(), self.prefs.borrow().clone());
        let usb = self.usb.borrow().clone();
        let now = Situation {
            wanted: !p.switched_off,
            tunnel_active: self.tunnel_active.get(),
            on_wifi: self.wifi_host.borrow().is_some(),
            usb: usb.is_some(),
            supported: info.supported,
            enabled: info.enabled,
            armed_port: info.armed_port,
            known_phone: p.armed_serial_no.is_some(),
        };
        if let Some(usb) = usb.filter(|u| now.arms_on_the_cable(self.plug_tried.borrow().as_ref() == Some(u))) {
            log::info!("wireless scrcpy: plugged in, arming");
            self.plug_tried.replace(Some(usb.clone()));
            glib::spawn_future_local(async move {
                me.perform(Op::Arming, true, |w, c| async move { w.arm_through(c, usb, false, true).await }).await;
            });
            return true;
        }
        if self.bridge.borrow().is_some() {
            return false;
        }
        if now.rearms_on_the_kept_port(p.port_persistent, self.kept_port_tried.get()) {
            log::info!("wireless scrcpy: the phone restarted, trying the port it kept");
            self.kept_port_tried.set(true);
            glib::spawn_future_local(async move {
                me.perform(Op::Arming, true, |w, c| async move {
                    let r = Rc::clone(&w).arm_on_the_open_port(c).await;
                    if let Err(NoBridge::PortClosed(_)) = r {
                        // adbd did not come back on it: not again until the next plug-in.
                        w.remember(|p| {
                            p.port_persistent = false;
                            p.armed_port = None;
                        });
                    }
                    r.map_err(|e| {
                        e.while_arming("Re-arming after the phone restarted didn't work. Plug the phone in for a few seconds to re-arm.")
                    })
                })
                .await;
            });
            return true;
        }
        let broken = self.bridge_failures.get() >= auto::BRIDGE_BROKEN_AFTER;
        let listed = self.wifi_adb.borrow().is_some();
        if !now.arms_over_wireless_debugging(broken, p.armed_port.is_some(), p.user_disarmed, listed) {
            return false;
        }
        let search = self.search.get();
        if search.running || search.next.is_some_and(|t| Instant::now() < t) {
            return false;
        }
        self.search.set(Search { running: true, ..search });
        let phone = self.sub_gen.get();
        glib::spawn_future_local(async move {
            let found = me.wireless_debugging().await;
            if me.sub_gen.get() != phone {
                // Another phone, or a new connection: it looks for itself.
                return me.search.set(Search::default());
            }
            let misses = if found.is_some() { 0 } else { me.search.get().misses + 1 };
            let wait = if found.is_some() { Duration::from_secs(60) } else { auto::search_backoff(misses) };
            me.search.set(Search { running: false, misses, next: Some(Instant::now() + wait) });
            let Some((target, ours)) = found else { return };
            log::info!("wireless scrcpy: arming over Wireless debugging");
            let ok = Rc::clone(&me)
                .perform(Op::Arming, true, |w, c| async move { w.arm_found(c, target, ours).await })
                .await;
            if !ok {
                // Something is wrong on the phone (it doesn't trust this computer): not every minute.
                me.search.set(Search { next: Some(Instant::now() + Duration::from_secs(600)), ..me.search.get() });
            }
        });
        // The search runs beside everything else.
        false
    }

    /// Arm with no cable, because the user asked.
    async fn arm_over_wifi(self: Rc<Self>, c: Arc<ConduitClient>) -> Result<(), String> {
        if let Some((target, ours)) = self.wireless_debugging().await {
            return self.arm_found(c, target, ours).await;
        }
        // adbd usually still listens on the shared port (only a restart of the phone or `adb usb` closes it).
        self.arm_on_the_open_port(c).await.map_err(|e| {
            e.while_arming(
                "Arming over Wi-Fi didn't connect: the phone's adb port is closed (it closes at every phone restart). \
                 Plug the phone in for a few seconds to arm it.",
            )
        })
    }

    /// The phone's Wireless debugging: listed by adb already, or found on this network by its serial number. `true`:
    /// this app has to connect adb to it, and to disconnect it again.
    async fn wireless_debugging(&self) -> Option<(Serial, bool)> {
        if let Some(listed) = self.wifi_adb.borrow().clone() {
            return Some((listed, false));
        }
        let (host, serial_no) = (self.wifi_host.borrow().clone()?, self.prefs.borrow().armed_serial_no.clone()?);
        let find = move || {
            let is_phone = |name: &str| conduit_adb::announced_serial_no(name) == Some(serial_no.as_str());
            lan::find_wireless_debugging(&host, Duration::from_secs(4), is_phone)
        };
        let found = self.ctx.hub.run(async move { tokio::task::spawn_blocking(find).await }).await?.ok()?;
        let address = found.map_err(|e| log::info!("wireless scrcpy: no search on this network ({e})")).ok()??;
        Serial::wifi_adb(&address).ok().map(|s| (s, true))
    }

    async fn arm_found(self: Rc<Self>, c: Arc<ConduitClient>, target: Serial, connect: bool) -> Result<(), String> {
        if !connect {
            return self.arm_through(c, target, true, false).await;
        }
        let adb = self.ctx.adb().ok_or("adb was not found")?;
        let (a, t) = (adb.clone(), target.clone());
        let connected = self.ctx.hub.run(async move { wl::connect_wireless_debugging(&a, &t).await }).await;
        let r = match connected {
            Some(Ok(())) => Rc::clone(&self).arm_through(c, target.clone(), true, false).await,
            Some(Err(e)) => Err(e.to_string()),
            None => Err("Arming was interrupted.".into()),
        };
        self.ctx.hub.spawn(async move { wl::disconnect_wireless_debugging(&adb, &target).await }, |()| {});
        r
    }

    /// Tells the phone to forward to the shared port and lets the bridge prove that adbd listens there.
    async fn arm_on_the_open_port(self: Rc<Self>, c: Arc<ConduitClient>) -> Result<(), NoBridge> {
        let host = self.wifi_host.borrow().clone().ok_or("The phone left Wi-Fi while arming.")?;
        if !self.info.get().enabled {
            let c1 = Arc::clone(&c);
            let info = self.call(async move { c1.adb_bridge_set_enabled(true).await }).await.map_err(|e| message(&e))?;
            self.info.set(info);
        }
        let c2 = Arc::clone(&c);
        let info = self.call(async move { c2.adb_bridge_arm(wl::SHARED_PORT).await }).await.map_err(|e| message(&e))?;
        self.info.set(info);
        match Rc::clone(&self).connect_bridge(Arc::clone(&c), host).await {
            Ok(()) => {
                self.remember(|p| p.armed_port = Some(wl::SHARED_PORT));
                Ok(())
            }
            Err(e @ NoBridge::Other(_)) => Err(e),
            Err(e) => {
                let _ = self.call(async move { c.adb_bridge_disarm().await }).await;
                let next = Some(Instant::now() + Duration::from_secs(600));
                self.search.set(Search { next, ..self.search.get() });
                Err(e)
            }
        }
    }

    /// Arms through `target`, the cable or (`over_wifi`) the phone's Wireless debugging.
    /// `by_itself`: nobody asked for it, so no window may close because of it.
    async fn arm_through(
        self: Rc<Self>,
        c: Arc<ConduitClient>,
        target: Serial,
        over_wifi: bool,
        by_itself: bool,
    ) -> Result<(), String> {
        self.arms_once_closed.set(false);
        let adb = self.ctx.adb().ok_or("adb was not found")?;
        let c1 = Arc::clone(&c);
        let info = self.call(async move { c1.adb_bridge_set_enabled(true).await }).await.map_err(|e| message(&e))?;
        self.info.set(info);
        let (a, u) = (adb.clone(), target.clone());
        let prep = self
            .ctx
            .hub
            .run(async move { wl::prepare_arm(&a, &u).await })
            .await
            .ok_or("Arming was interrupted.")?
            .map_err(|e| e.to_string())?;
        // Wireless debugging must be the phone's own: an mDNS name only claims a serial, and an address found by
        // one has to answer with the serial that was looked for.
        if over_wifi {
            let known = self.prefs.borrow().armed_serial_no.clone();
            let expected = target.mdns_serial_no().map(str::to_owned).or(known);
            if expected.is_some_and(|e| e != prep.serial_no) {
                *self.wifi_adb.borrow_mut() = None;
                return Err("The Wireless debugging device isn't this phone, so Conduit left it alone.".into());
            }
        }
        if prep.plan.waits(by_itself, self.window_open()) {
            log::info!("wireless scrcpy: a window of the phone is open, arming waits");
            self.arms_once_closed.set(true);
            return Ok(());
        }
        let port = prep.plan.port();
        // Tell the phone first: restarting adbd below can drop a USB control tunnel.
        let c2 = Arc::clone(&c);
        let info = self.call(async move { c2.adb_bridge_arm(port).await }).await.map_err(|e| message(&e))?;
        self.info.set(info);
        let (a, t) = (adb.clone(), target.clone());
        if let ArmPlan::Rearm(_) = prep.plan {
            let plan = prep.plan;
            let t = target.clone();
            let applied = self
                .ctx
                .hub
                .run(async move {
                    if over_wifi {
                        wl::apply_arm_over_wifi(&adb, &t, plan).await
                    } else {
                        wl::apply_arm(&adb, &t, plan).await
                    }
                })
                .await;
            match applied {
                Some(Ok(_)) => {}
                other => {
                    let c3 = Arc::clone(&c);
                    let _ = self.call(async move { c3.adb_bridge_disarm().await }).await;
                    return Err(match other {
                        Some(Err(e)) => e.to_string(),
                        _ => "Arming was interrupted.".into(),
                    });
                }
            }
        }
        if !self.is_current(&c) {
            return Err(OTHER_PHONE.into());
        }
        // With the cable: adbd listens on the port again after a restart, so no cable is needed then.
        let kept = if over_wifi {
            self.prefs.borrow().port_persistent
        } else {
            self.ctx.hub.run(async move { wl::keep_port(&a, &t, true).await }).await.unwrap_or(false)
        };
        self.remember(|p| {
            p.armed_serial_no = Some(prep.serial_no);
            p.armed_port = Some(port);
            p.port_persistent = kept;
            p.user_disarmed = false;
            p.switched_off = false;
        });
        self.bridge_failures.set(0);
        self.last_activity.set(Instant::now());
        if !over_wifi {
            *self.notice.borrow_mut() = Some(if kept {
                format!("Armed on port {port}, shared with Shizuku. It comes back after a phone restart, so no cable is needed again.")
            } else {
                format!("Armed on port {port}, shared with Shizuku. Unplug the cable to keep using scrcpy over encrypted Wi-Fi; after a phone restart, plug in once.")
            });
            return Ok(());
        }
        // `adb tcpip` dropped the Wireless debugging link; the bridge's own `ro.serialno` check
        // proves the port took. adbd needs a moment to listen again.
        *self.wifi_adb.borrow_mut() = None;
        let host = self.wifi_host.borrow().clone().ok_or("The phone left Wi-Fi while arming.")?;
        let mut last = String::new();
        for attempt in 0..3u64 {
            glib::timeout_future(Duration::from_millis(1500 + 1500 * attempt)).await;
            if self.bridge.borrow().is_some() {
                break;
            }
            match Rc::clone(&self).connect_bridge(Arc::clone(&c), host.clone()).await {
                Ok(()) => {
                    *self.notice.borrow_mut() =
                        Some(format!("Armed on port {port} over Wi-Fi. scrcpy runs through the encrypted bridge."));
                    return Ok(());
                }
                Err(e) => last = e.text(),
            }
        }
        Err(format!("Armed on port {port}, but the bridge didn't answer yet ({last}). Conduit keeps retrying."))
    }

    /// The phone stops forwarding and forgets the port. The shared 5555 stays open for Shizuku; an
    /// older build's port is closed over USB or cable-free through the bridge.
    /// `turn_off` also turns the phone's switch off.
    pub fn disarm(&self, turn_off: bool) {
        let Some(me) = self.rc() else { return };
        // Pressed Disarm: stays disarmed until Arm or the switch. Turned off: the switch says so.
        self.remember(|p| p.user_disarmed = !turn_off);
        // Still on the cable: that is no new plug-in either.
        self.plug_tried.replace(self.usb.borrow().clone());
        self.arms_once_closed.set(false);
        glib::spawn_future_local(async move {
            me.clone()
                .perform(Op::Disarming, false, move |w, c| async move { w.disarm_body(c, turn_off).await })
                .await;
        });
    }

    async fn disarm_body(self: Rc<Self>, c: Arc<ConduitClient>, turn_off: bool) -> Result<(), String> {
        let usb = self.usb.borrow().clone();
        let target = usb
            .clone()
            .or_else(|| self.bridge.borrow().clone())
            .or_else(|| self.wifi_adb.borrow().clone());
        // What this computer knows, for a phone that adb can't ask right now.
        let armed = self.info.get().armed_port.or(self.prefs.borrow().armed_port);
        let mut port = match armed {
            Some(p) if wl::disarm_closes_port(p) => PortAfterDisarm::StillOpen,
            _ => PortAfterDisarm::Shared,
        };
        if let (true, Some(t), Some(adb)) = (turn_off, target.clone(), self.ctx.adb()) {
            self.forget_kept_port(adb, t).await;
        }
        if let (Some(t), Some(adb)) = (target, self.ctx.adb()) {
            let via_usb = usb.as_ref() == Some(&t);
            let answer = self
                .ctx
                .hub
                .run(async move {
                    let port = wl::release_port(&adb, &t).await;
                    if port == PortAfterDisarm::Closed && via_usb {
                        let _ = wl::wait_for_usb_device(&adb, &t).await;
                    }
                    port
                })
                .await;
            if let Some(known @ (PortAfterDisarm::Shared | PortAfterDisarm::Closed)) = answer {
                port = known;
            }
        }
        if !self.is_current(&c) {
            return Err(OTHER_PHONE.into());
        }
        Rc::clone(&self).teardown(None).await;
        let info = self.retrying(&c, |c| async move { c.adb_bridge_disarm().await }).await.map_err(|e| message(&e))?;
        self.info.set(info);
        if turn_off {
            let info = self
                .retrying(&c, |c| async move { c.adb_bridge_set_enabled(false).await })
                .await
                .map_err(|e| message(&e))?;
            self.info.set(info);
        }
        if !self.is_current(&c) {
            return Err(OTHER_PHONE.into());
        }
        self.prefs.borrow_mut().armed_port = None;
        self.save_prefs();
        let notice = match port {
            PortAfterDisarm::Closed => None,
            PortAfterDisarm::Shared => Some("The phone stopped forwarding. adb stays on port 5555 for Shizuku."),
            PortAfterDisarm::StillOpen => Some(
                "The phone stopped forwarding, but its adb port stays open until the phone restarts or you disarm with the cable plugged in.",
            ),
        };
        if let Some(text) = notice {
            *self.notice.borrow_mut() = Some(text.into());
        }
        Ok(())
    }

    /// adbd no longer opens the port by itself when the phone starts.
    async fn forget_kept_port(&self, adb: Adb, target: Serial) {
        if self.prefs.borrow().port_persistent {
            self.ctx.hub.run(async move { wl::keep_port(&adb, &target, false).await }).await;
            self.remember(|p| p.port_persistent = false);
        }
    }

    /// Unpairing the phone in use: its adb should not open the port at every start for a computer that is gone.
    pub fn unpairing(&self) {
        let target = self.usb.borrow().clone().or_else(|| self.bridge.borrow().clone());
        if let (true, Some(t), Some(adb)) = (self.prefs.borrow().port_persistent, target, self.ctx.adb()) {
            self.ctx.hub.spawn(async move { wl::keep_port(&adb, &t, false).await }, |_| {});
        }
    }

    /// The active phone is about to change: its bridge stops being a target for anything at once.
    /// The caller closes it with [`close_left_bridge`](Self::close_left_bridge) when the sessions
    /// that still finish through it are done.
    pub fn phone_leaving(&self) -> Option<(Serial, Option<Arc<ConduitClient>>)> {
        self.leaving.set(true);
        let client = self.client.borrow().clone();
        let serial = self.bridge.borrow_mut().take()?;
        *self.connected_host.borrow_mut() = None;
        if let Some(c) = &client {
            let _ = c.set_adb_bridge_serial(None);
        }
        self.prefs.borrow_mut().last_bridge_serial = None;
        self.save_prefs();
        Some((serial, client))
    }

    pub async fn close_left_bridge(&self, serial: Serial, client: Option<Arc<ConduitClient>>) {
        if let Some(adb) = self.ctx.adb() {
            let _ = self.ctx.hub.run(async move { wl::disconnect_bridge(&adb, &serial).await }).await;
        }
        if let Some(c) = &client {
            c.stop_adb_bridge();
        }
        self.drop_off_main(client);
    }

    /// Another phone is the active one: its own armed port, and no word about the previous phone.
    pub fn reload_prefs(&self) {
        *self.prefs.borrow_mut() = WirelessPrefs::read(&self.ctx.settings.borrow().extra);
        self.leaving.set(false);
        self.plug_tried.replace(None);
        self.kept_port_tried.set(false);
        self.search.set(Search { running: self.search.get().running, ..Search::default() });
        self.bridge_failures.set(0);
        self.info.set(NO_INFO);
        *self.wifi_adb.borrow_mut() = None;
        *self.last_error.borrow_mut() = None;
        *self.notice.borrow_mut() = None;
        self.retry_after.set(None);
        self.lost_at.set(None);
        self.health_failures.set(0);
        self.emit();
    }

    /// Whether `c` is still the active phone's client.
    fn is_current(&self, c: &Arc<ConduitClient>) -> bool {
        self.client.borrow().as_ref().is_some_and(|now| Arc::ptr_eq(now, c))
    }

    /// Removes a bridge serial an earlier run left in `adb devices` (crash, kill).
    pub fn cleanup_stale_entry(&self) {
        // While connecting, the saved serial is the one being connected, not a stale one.
        if self.bridge.borrow().is_some() || self.busy.get().is_some() {
            return;
        }
        let Some(stale) = self.prefs.borrow().last_bridge_serial.clone() else { return };
        self.prefs.borrow_mut().last_bridge_serial = None;
        self.save_prefs();
        let (Ok(serial), Some(adb)) = (Serial::parse_bridge(&stale), self.ctx.adb()) else { return };
        self.ctx.hub.spawn(async move { wl::disconnect_bridge(&adb, &serial).await }, |_| {});
    }

    /// Quit: the bridge and its client, for [`super::quit::wind_down`] to close at the very end. It
    /// still works: PC Mode puts the phone's settings back through it.
    pub fn take_for_quit(&self) -> (Option<Serial>, Option<Arc<ConduitClient>>) {
        if let Some(s) = self.subscription.borrow_mut().take() {
            s.cancel();
        }
        let serial = self.bridge.borrow_mut().take();
        if serial.is_some() {
            self.prefs.borrow_mut().last_bridge_serial = None;
            // A settings write can't finish after the main loop is gone; the stale entry is then
            // removed at the next start, which is harmless.
            let p = self.prefs.borrow().clone();
            let mut s = self.ctx.settings.borrow().clone();
            p.write(&mut s.extra);
            let _ = s.save();
        }
        (serial, self.client.borrow().clone())
    }

    // ---- Bridge lifecycle -------------------------------------------------------------------

    fn reconcile(&self) {
        if self.busy.get().is_some() || self.arm_by_itself() {
            return;
        }
        let info = self.info.get();
        let wanted = bridge_wanted(
            self.tunnel_active.get(),
            self.wifi_host.borrow().is_some(),
            self.usb.borrow().is_some(),
            &info,
            self.prefs.borrow().armed_serial_no.is_some(),
        );
        let Some(me) = self.rc() else { return };
        if self.bridge.borrow().is_some() {
            let kept = bridge_kept(
                wanted,
                *self.wifi_host.borrow() == *self.connected_host.borrow(),
                self.tunnel_active.get(),
                self.usb.borrow().is_some(),
                &info,
                self.lost_at.get().map(|t| t.elapsed()),
            );
            if !kept && !self.tearing.get() {
                self.tearing.set(true);
                glib::spawn_future_local(async move { me.teardown(None).await });
            }
            return;
        }
        if !wanted || self.retry_after.get().is_some_and(|t| Instant::now() < t) {
            return;
        }
        let Some(host) = self.wifi_host.borrow().clone() else { return };
        glib::spawn_future_local(async move {
            me.clone().perform(Op::Connecting, true, move |w, c| async move { w.connect_bridge(c, host).await.map_err(NoBridge::text) }).await;
        });
    }

    async fn connect_bridge(self: Rc<Self>, c: Arc<ConduitClient>, host: String) -> Result<(), NoBridge> {
        let adb = self.ctx.adb().ok_or("adb was not found")?;
        let expected = self.prefs.borrow().armed_serial_no.clone().ok_or("Arm Wireless scrcpy with the cable first.")?;
        let c1 = Arc::clone(&c);
        let port = self.call(async move { c1.start_adb_bridge().await }).await.map_err(|e| message(&e))?;
        let serial = Serial::bridge(port).map_err(|_| "The bridge picked an unusable port.".to_owned())?;
        self.prefs.borrow_mut().last_bridge_serial = Some(serial.as_str().to_owned());
        self.save_prefs();
        let (a, s) = (adb.clone(), serial.clone());
        let verified = self.ctx.hub.run(async move { connect_verified(&a, &s, &expected).await }).await;
        let current = self.is_current(&c);
        if !current || !matches!(verified, Some(Ok(()))) {
            let s = serial.clone();
            let _ = self.ctx.hub.run(async move { wl::disconnect_bridge(&adb, &s).await }).await;
            c.stop_adb_bridge();
            self.prefs.borrow_mut().last_bridge_serial = None;
            self.save_prefs();
            if !current {
                return Err(OTHER_PHONE.into());
            }
            self.retry_after.set(Some(Instant::now() + Duration::from_secs(30)));
            return Err(match verified {
                Some(Err(e)) if self.tunnel_active.get() => {
                    self.bridge_failures.set(self.bridge_failures.get() + 1);
                    NoBridge::PortClosed(e)
                }
                Some(Err(e)) => NoBridge::Other(e),
                _ => "Connecting was interrupted.".into(),
            });
        }
        *self.bridge.borrow_mut() = Some(serial.clone());
        *self.connected_host.borrow_mut() = Some(host);
        // Cable-free phone -> computer clipboard sync runs through the verified bridge.
        if c.set_adb_bridge_serial(Some(serial.as_str().to_owned())).is_err() {
            log::warn!("bridge serial rejected by the core");
        }
        self.health_failures.set(0);
        self.bridge_failures.set(0);
        self.last_activity.set(Instant::now());
        self.retry_after.set(None);
        Ok(())
    }

    /// `adb disconnect` first so adb keeps no offline loopback entry, then stop the proxy of
    /// `owner` (the current client when `None`), never one a reconnect created meanwhile (F-25).
    async fn teardown(self: Rc<Self>, owner: Option<Arc<ConduitClient>>) {
        let explicit = owner.is_some();
        let owner = owner.or_else(|| self.client.borrow().clone());
        let Some(serial) = self.bridge.borrow().clone() else {
            self.tearing.set(false);
            // A connect in flight owns the current client's proxy: never stop it from here.
            let connecting = matches!(self.busy.get(), Some(Op::Connecting | Op::Arming));
            if explicit || !connecting {
                if let Some(o) = &owner {
                    o.stop_adb_bridge();
                }
            }
            self.drop_off_main(owner);
            return;
        };
        let claimed = self.busy.get().is_none();
        if claimed {
            self.busy.set(Some(Op::Disarming));
        }
        *self.bridge.borrow_mut() = None;
        *self.connected_host.borrow_mut() = None;
        self.tearing.set(false);
        if let Some(o) = &owner {
            let _ = o.set_adb_bridge_serial(None);
        }
        self.emit();
        if let Some(adb) = self.ctx.adb() {
            let s = serial.clone();
            let _ = self.ctx.hub.run(async move { wl::disconnect_bridge(&adb, &s).await }).await;
        }
        let current = self.client.borrow().clone();
        let is_current = matches!((&owner, &current), (Some(o), Some(c)) if Arc::ptr_eq(o, c));
        if !is_current || self.bridge.borrow().is_none() {
            if let Some(o) = &owner {
                o.stop_adb_bridge();
            }
            let stale = self.prefs.borrow().last_bridge_serial.as_deref() == Some(serial.as_str());
            if stale {
                self.prefs.borrow_mut().last_bridge_serial = None;
                self.save_prefs();
            }
        }
        self.drop_off_main(owner);
        if claimed {
            self.busy.set(None);
            self.emit();
            self.reconcile();
        }
    }

    // ---- Timer: reconnect retry, idle auto-disarm, bridge health ------------------------------

    pub fn start_timer(&self) {
        let weak = self.me.clone();
        glib::timeout_add_seconds_local(15, move || {
            let Some(w) = weak.upgrade() else { return glib::ControlFlow::Break };
            w.reconcile();
            w.check_idle();
            w.check_health();
            w.refresh_wifi_adb();
            w.cleanup_stale_entry();
            glib::ControlFlow::Continue
        });
    }

    /// Looks for the paired phone's Wireless debugging entry (host-only `adb devices -l`) while
    /// arming or disarming needs adb and no cable or bridge provides it.
    fn refresh_wifi_adb(&self) {
        let info = self.info.get();
        let host = self.wifi_host.borrow().clone();
        let looking = self.tunnel_active.get()
            && info.supported
            && (info.armed_port.is_none() || self.bridge_failures.get() >= auto::BRIDGE_BROKEN_AFTER)
            && self.usb.borrow().is_none()
            && self.bridge.borrow().is_none()
            && self.busy.get().is_none();
        let (Some(host), true, Some(adb), Some(me)) = (host, looking, self.ctx.adb(), self.rc()) else {
            if self.wifi_adb.borrow_mut().take().is_some() {
                self.emit();
            }
            return;
        };
        if self.scan_running.replace(true) {
            return;
        }
        let armed = self.prefs.borrow().armed_serial_no.clone();
        self.ctx.hub.spawn(
            async move {
                let entries = adb.devices().await.ok()?;
                wl::wifi_adb_candidate(&entries, &host, armed.as_deref())
            },
            move |found| {
                me.scan_running.set(false);
                // The world may have moved on (cable in, armed) while adb answered.
                let still = me.usb.borrow().is_none() && me.bridge.borrow().is_none() && me.busy.get().is_none();
                let found = found.filter(|_| still);
                if *me.wifi_adb.borrow() != found {
                    *me.wifi_adb.borrow_mut() = found;
                    me.emit();
                }
            },
        );
    }

    fn window_open(&self) -> bool {
        self.owner.upgrade().is_some_and(|o| o.anything_streams())
    }

    fn check_idle(&self) {
        let idle = self.prefs.borrow().idle;
        if idle == IdleAutoDisarm::Off || self.info.get().armed_port.is_none() || self.busy.get().is_some() {
            return;
        }
        if self.window_open() {
            self.last_activity.set(Instant::now());
            return;
        }
        // Only when the port can actually be closed: over USB or through the bridge.
        if self.usb.borrow().is_none() && self.bridge.borrow().is_none() {
            return;
        }
        if idle.is_due(self.last_activity.get().elapsed()) {
            log::info!("wireless scrcpy: idle auto-disarm");
            self.disarm(false);
        }
    }

    /// The phone restarts adbd when it locks off the cable in some USB modes; adb then drops the
    /// bridge device. Re-attach and re-verify; after three failed checks rebuild the bridge.
    fn check_health(&self) {
        let Some(serial) = self.bridge.borrow().clone() else { return };
        if self.busy.get().is_some() || self.health_running.get() {
            return;
        }
        let (Some(adb), Some(expected), Some(me)) =
            (self.ctx.adb(), self.prefs.borrow().armed_serial_no.clone(), self.rc())
        else {
            return;
        };
        self.health_running.set(true);
        let client = self.client.borrow().clone();
        glib::spawn_future_local(async move {
            let s = serial.clone();
            let health = me
                .ctx
                .hub
                .run(async move {
                    if device_state(&adb, &s).await.as_deref() == Some("device") {
                        return Health::Ok;
                    }
                    let _ = adb.run(None, &["connect", s.as_str()], Duration::from_secs(8)).await;
                    if device_state(&adb, &s).await.as_deref() != Some("device") {
                        return Health::Down;
                    }
                    let answer = conduit_scrcpy::phone::serial_no(&adb, &s).await.ok();
                    match bridge_health(answer.as_deref(), &expected) {
                        Health::WrongPhone => {
                            // Another device answers on the bridge port: stop routing anything
                            // through it right now, before any other step.
                            if let Some(c) = &client {
                                let _ = c.set_adb_bridge_serial(None);
                            }
                            wl::disconnect_bridge(&adb, &s).await;
                            Health::WrongPhone
                        }
                        other => other,
                    }
                })
                .await
                .unwrap_or(Health::Down);
            me.health_running.set(false);
            match health {
                Health::Ok => {
                    me.health_failures.set(0);
                    return;
                }
                Health::WrongPhone => {
                    log::warn!("wireless scrcpy: the bridge reached a different device; tearing it down");
                    me.health_failures.set(0);
                    me.retry_after.set(Some(Instant::now() + Duration::from_secs(30)));
                    if me.bridge.borrow().as_ref() == Some(&serial) {
                        Rc::clone(&me).teardown(None).await;
                        me.reconcile();
                    }
                    return;
                }
                Health::Down => {}
            }
            me.health_failures.set(me.health_failures.get() + 1);
            if me.health_failures.get() < 3 || me.bridge.borrow().as_ref() != Some(&serial) {
                return;
            }
            me.health_failures.set(0);
            log::info!("wireless scrcpy: rebuilding the bridge");
            Rc::clone(&me).teardown(None).await;
            me.reconcile();
        });
    }

    // ---- Plumbing ---------------------------------------------------------------------------

    /// A client's `Drop` stops its runtime; never let the last reference go on the GTK thread.
    fn drop_off_main(&self, c: Option<Arc<ConduitClient>>) {
        if let Some(c) = c {
            self.ctx.hub.spawn_blocking(move || drop(c), |_| {});
        }
    }

    /// Runs one operation at a time, then re-evaluates the bridge. `quiet` keeps the messages,
    /// so a background reconnect never wipes what the user just read. `true` on success.
    async fn perform<F, Fut>(self: Rc<Self>, op: Op, quiet: bool, body: F) -> bool
    where
        F: FnOnce(Rc<Self>, Arc<ConduitClient>) -> Fut,
        Fut: Future<Output = Result<(), String>>,
    {
        if self.busy.get().is_some() {
            return false;
        }
        let Some(client) = self.client.borrow().clone() else { return false };
        self.busy.set(Some(op));
        if !quiet {
            *self.last_error.borrow_mut() = None;
            *self.notice.borrow_mut() = None;
        }
        self.emit();
        let r = body(Rc::clone(&self), client).await;
        self.busy.set(None);
        let ok = match r {
            Ok(()) => true,
            Err(e) if e == OTHER_PHONE => false,
            Err(e) => {
                log::info!("wireless scrcpy: {:?} failed", op);
                *self.last_error.borrow_mut() = Some(e);
                false
            }
        };
        if let Some(c) = self.client.borrow().as_ref() {
            self.info.set(c.adb_bridge_info());
        }
        self.emit();
        self.reconcile();
        ok
    }

    /// Runs a client future on the hub runtime.
    async fn call<T, Fut>(&self, fut: Fut) -> Result<T, ConduitError>
    where
        T: Send + 'static,
        Fut: Future<Output = Result<T, ConduitError>> + Send + 'static,
    {
        self.ctx.hub.run(fut).await.unwrap_or(Err(ConduitError::NotConnected))
    }

    /// Control calls right after an adbd restart can race a USB tunnel reconnect.
    async fn retrying<T, F, Fut>(&self, client: &Arc<ConduitClient>, mut f: F) -> Result<T, ConduitError>
    where
        T: Send + 'static,
        F: FnMut(Arc<ConduitClient>) -> Fut,
        Fut: Future<Output = Result<T, ConduitError>> + Send + 'static,
    {
        for attempt in 0..4u64 {
            // Never on to the client of another phone.
            if !self.is_current(client) {
                break;
            }
            match self.call(f(Arc::clone(client))).await {
                Ok(v) => return Ok(v),
                Err(ConduitError::NotConnected | ConduitError::Timeout) => {}
                Err(e) => return Err(e),
            }
            glib::timeout_future(Duration::from_millis(750 * (attempt + 1))).await;
        }
        Err(ConduitError::NotConnected)
    }
}

/// Result of one bridge health check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Ok,
    /// Unreachable or unreadable: counted, rebuilt after three in a row.
    Down,
    /// A device with another `ro.serialno` answers: unpublished and torn down at once.
    WrongPhone,
}

/// Classifies the `ro.serialno` read through a reachable bridge (`None`: could not be read).
fn bridge_health(answer: Option<&str>, expected: &str) -> Health {
    match answer {
        Some(no) if no == expected => Health::Ok,
        Some(_) => Health::WrongPhone,
        None => Health::Down,
    }
}

/// `adb -s <bridge> get-state`.
async fn device_state(adb: &Adb, serial: &Serial) -> Option<String> {
    let out = adb.run(Some(serial), &["get-state"], Duration::from_secs(3)).await.ok()?;
    if String::from_utf8_lossy(&out.stderr).contains("unauthorized") {
        return Some("unauthorized".into());
    }
    wl::parse_state(&out.stdout_text())
}

/// `adb connect 127.0.0.1:<port>`, waits for the device, then checks `ro.serialno`.
async fn connect_verified(adb: &Adb, serial: &Serial, expected: &str) -> Result<(), String> {
    let out = adb
        .run(None, &["connect", serial.as_str()], Duration::from_secs(10))
        .await
        .map_err(|e| format!("adb couldn't connect through the bridge: {e}"))?;
    if let ConnectResult::Failed(why) = wl::parse_connect(&out.stdout_text()) {
        return Err(format!("adb couldn't connect through the bridge: {why}"));
    }
    let mut state = None;
    for _ in 0..20 {
        state = device_state(adb, serial).await;
        if matches!(state.as_deref(), Some("device" | "unauthorized")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    match state.as_deref() {
        Some("device") => {}
        Some("unauthorized") => {
            return Err("The phone asked to allow USB debugging for this computer. Allow it, then try again.".into())
        }
        _ => return Err("The phone's adb didn't answer through the bridge.".into()),
    }
    let answered = conduit_scrcpy::phone::serial_no(adb, serial).await.ok();
    if answered.as_deref() != Some(expected) {
        return Err("A different device answered through the bridge, so Conduit disconnected it.".into());
    }
    Ok(())
}

/// For the idle picker.
pub fn idle_labels() -> Vec<&'static str> {
    prefs::IDLE_CHOICES.iter().map(|i| i.label()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_serial_mismatch_is_not_a_soft_failure() {
        assert_eq!(bridge_health(Some("ABC123"), "ABC123"), Health::Ok);
        assert_eq!(bridge_health(Some("OTHER"), "ABC123"), Health::WrongPhone);
        assert_eq!(bridge_health(Some(""), "ABC123"), Health::WrongPhone);
        assert_eq!(bridge_health(None, "ABC123"), Health::Down);
    }

    #[test]
    fn only_an_unanswered_port_counts_as_closed() {
        const CLOSED: &str = "Plug the phone in";
        assert_eq!(NoBridge::PortClosed("no answer".into()).while_arming(CLOSED), CLOSED);
        for e in [ConduitError::Remote { status: 409 }, ConduitError::Timeout, ConduitError::NotConnected] {
            let e = NoBridge::from(message(&e));
            let NoBridge::Other(said) = &e else { panic!("{e:?} is not about the port") };
            let said = said.clone();
            assert_eq!(e.while_arming(CLOSED), said, "the real reason is shown");
        }
        // `perform` recognises it and stays quiet.
        assert_eq!(NoBridge::from(OTHER_PHONE).while_arming(CLOSED), OTHER_PHONE);
    }

    fn base() -> StatusInputs {
        StatusInputs { tunnel_active: true, supported: true, peer_known: true, ..StatusInputs::default() }
    }

    #[test]
    fn labels_follow_the_macos_order() {
        let mut s = StatusInputs::default();
        assert_eq!(s.label(), "Phone offline");
        s.tunnel_active = true;
        assert_eq!(s.label(), "Checking phone…");
        s.peer_known = true;
        assert_eq!(s.label(), "Update phone app");
        let mut s = base();
        assert_eq!(s.label(), "Off");
        s.remembered_port = true;
        s.port_is_ours = true;
        assert_eq!(s.label(), "Off on phone");
        s.enabled = true;
        assert_eq!(s.label(), "Re-arm needed");
        s.usb_attached = true;
        assert_eq!(s.label(), "Ready to re-arm");
        s.armed_port = Some(50123);
        assert_eq!(s.label(), "Armed · port 50123");
        s.bridge_ready = true;
        assert_eq!(s.label(), "Connected · encrypted");
        s.busy = Some(Op::Disarming);
        assert_eq!(s.label(), "Disarming…");
    }

    #[test]
    fn arm_and_disarm_need_the_right_link() {
        let mut s = base();
        s.enabled = true;
        assert!(s.can_toggle());
        assert!(!s.can_arm(), "the first time needs the cable");
        s.usb_attached = true;
        assert!(s.can_arm());
        assert!(!s.can_disarm(), "nothing armed, nothing open");
        s.armed_port = Some(50000);
        assert!(s.can_disarm());
        // Switch off on the phone, port maybe still open: disarm only with the cable.
        let mut s = base();
        s.remembered_port = true;
        s.port_is_ours = true;
        assert!(s.port_may_be_open());
        assert!(!s.can_disarm());
        s.usb_attached = true;
        assert!(s.can_disarm());
        s.busy = Some(Op::Arming);
        assert!(!s.can_disarm() && !s.can_arm());
    }

    #[test]
    fn bridge_is_wanted_only_off_the_cable_on_wifi_when_armed() {
        let armed = AdbBridgeInfo { supported: true, enabled: true, armed_port: Some(50000) };
        assert!(bridge_wanted(true, true, false, &armed, true));
        assert!(!bridge_wanted(true, true, true, &armed, true), "USB wins");
        assert!(!bridge_wanted(true, false, false, &armed, true), "tunnel not on Wi-Fi");
        assert!(!bridge_wanted(true, true, false, &armed, false), "never armed here");
        assert!(!bridge_wanted(false, true, false, &armed, true));
        let unarmed = AdbBridgeInfo { armed_port: None, ..armed };
        assert!(!bridge_wanted(true, true, false, &unarmed, true));
    }

    #[test]
    fn wireless_debugging_arms_without_the_cable() {
        let mut s = base();
        s.enabled = true;
        assert_eq!(s.label(), "Needs cable once");
        assert_eq!(s.arm_label(), "Arm via USB");
        assert!(s.arm_tooltip().is_some());
        assert!(s.detail().contains("arms by itself"));
        s.known_phone = true;
        assert!(!s.can_arm(), "the phone isn't on this network");
        s.on_wifi = true;
        assert!(s.can_arm(), "found by its serial number");
        assert!(s.detail().contains("Keep Wireless debugging on"));
        (s.known_phone, s.on_wifi) = (false, false);
        s.wifi_adb = true;
        assert!(s.can_arm());
        assert_eq!(s.label(), "Ready to arm");
        assert_eq!(s.arm_label(), "Arm over Wi-Fi");
        assert_eq!(s.arm_tooltip(), None);
        s.remembered_port = true;
        assert_eq!(s.label(), "Ready to re-arm");
        assert_eq!(s.arm_label(), "Re-arm over Wi-Fi");
        // The cable wins when both are there.
        s.usb_attached = true;
        assert_eq!(s.arm_label(), "Re-arm via USB");
        // Switch off on the phone with the port maybe open: Wireless debugging can disarm too.
        let mut s = base();
        s.remembered_port = true;
        s.port_is_ours = true;
        s.wifi_adb = true;
        assert!(s.can_disarm());
    }

    /// Android 9 and 10 have no Wireless debugging: nobody is sent to look for it.
    #[test]
    fn an_old_android_is_armed_with_the_cable() {
        for known_phone in [true, false] {
            for (enabled, remembered_port, user_disarmed) in [(false, false, false), (true, false, false), (true, true, false), (true, false, true)] {
                let s = StatusInputs { cable_only: true, on_wifi: true, known_phone, enabled, remembered_port, user_disarmed, ..base() };
                assert!(!s.detail().contains("Wireless debugging"), "{}", s.detail());
                assert_eq!(s.can_arm(), user_disarmed && known_phone, "{}", s.detail());
                assert!(!s.route_hint().contains("Wireless debugging"), "{}", s.route_hint());
            }
        }
        assert_eq!(StatusInputs { cable_only: true, on_wifi: true, known_phone: true, enabled: true, ..base() }.label(), "Needs cable once");
    }

    #[test]
    fn a_page_without_a_picture_says_what_brings_it_back() {
        let hint = |f: &dyn Fn(&mut StatusInputs)| {
            let mut s = base();
            f(&mut s);
            s.route_hint()
        };
        assert_eq!(hint(&|s| s.tunnel_active = false), "Connect your phone first");
        assert_eq!(hint(&|_| {}), "Plug the phone in once to turn on scrcpy over Wi-Fi");
        assert_eq!(hint(&|s| s.switched_off = true), "Turn on Wireless scrcpy in Settings");
        assert_eq!(hint(&|s| s.busy = Some(Op::Arming)), "Turning on scrcpy over Wi-Fi…");
        let away = |s: &mut StatusInputs| (s.enabled, s.on_wifi, s.known_phone) = (true, true, true);
        assert!(hint(&away).starts_with("Arming over Wireless debugging"));
        assert!(hint(&|s| {
            away(s);
            s.user_disarmed = true;
        })
        .starts_with("Disarmed"));
        let restarted = |s: &mut StatusInputs| (s.enabled, s.remembered_port) = (true, true);
        assert!(hint(&restarted).starts_with("Your phone restarted"));
        assert!(hint(&|s| (s.enabled, s.armed_port) = (true, Some(5555))).starts_with("Connecting"));
    }

    #[test]
    fn the_shared_port_is_nothing_to_close() {
        // Switched off on the phone after an arm on 5555: Shizuku keeps it, so no Disarm is offered.
        let s = StatusInputs { remembered_port: true, usb_attached: true, ..base() };
        assert_eq!(s.label(), "Off");
        assert!(!s.port_may_be_open() && !s.can_disarm());
        assert!(!s.detail().contains("stays open"));
        // After a phone restart it is armed again like any other.
        let s = StatusInputs { enabled: true, ..s };
        assert_eq!(s.label(), "Ready to re-arm");
    }

    #[test]
    fn bridge_survives_a_short_tunnel_outage_only() {
        let armed = AdbBridgeInfo { supported: false, enabled: true, armed_port: Some(50000) };
        let short = Some(Duration::from_secs(5));
        assert!(bridge_kept(false, false, false, false, &armed, short), "control-tunnel blip");
        assert!(!bridge_kept(false, false, false, false, &armed, Some(BRIDGE_HOLD)), "hold expired");
        assert!(!bridge_kept(false, false, false, false, &armed, None), "never was active");
        assert!(!bridge_kept(false, false, false, true, &armed, short), "cable plugged in");
        assert!(!bridge_kept(false, false, true, false, &armed, short), "tunnel back on USB");
        let off = AdbBridgeInfo { enabled: false, armed_port: None, ..armed };
        assert!(!bridge_kept(false, false, false, false, &off, short), "turned off on the phone");
        assert!(bridge_kept(true, true, true, false, &armed, None));
        assert!(!bridge_kept(true, false, true, false, &armed, None), "phone moved to another address");
        // The status text stays honest while held.
        let s = StatusInputs { bridge_ready: true, enabled: true, armed_port: Some(50000), ..StatusInputs::default() };
        assert_eq!(s.label(), "Connected · encrypted");
        assert!(s.detail().contains("reconnecting"));
    }

    #[test]
    fn error_messages() {
        assert!(message(&ConduitError::Remote { status: 409 }).contains("turned off on the phone"));
        assert!(message(&ConduitError::Remote { status: 404 }).contains("Update Conduit"));
        assert_eq!(message(&ConduitError::NotConnected), "The phone isn't connected.");
        assert_eq!(idle_labels().len(), 3);
    }
}
