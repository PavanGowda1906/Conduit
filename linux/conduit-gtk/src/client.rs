//! `ClientHub`: the one owner of the Rust core client on the GTK side.
//!
//! * It owns a dedicated multi-thread tokio runtime (`conduit-gtk`). `ConduitClient`'s async
//!   methods need a tokio context (timers, `tokio::spawn` in `start_pairing_session`), so every
//!   call runs on this runtime and its result comes back to the GLib main loop through a
//!   `tokio::sync::oneshot` awaited by `glib::spawn_future_local`. The GTK thread never blocks.
//! * Every listener trait the core exports (session, USB presence, telemetry, notifications,
//!   clipboard) is implemented by one [`ChannelListener`] that forwards into an unbounded
//!   `async_channel`; `app.rs` drains it on the main loop and fans events out to [`HubEvent`]
//!   subscribers registered with [`ClientHub::subscribe`].
//! * One client serves one phone. `detach()` cancels its subscriptions and forgets it at once;
//!   `retire()` shuts it down and drops it (R-01), so switching phones, unpairing and pairing
//!   again never leave an adb watcher or tunnel behind. `reset()` does both.
//! * Every client has a generation. Events still queued from a detached client, and answers to
//!   calls made on it, are dropped: nothing of one phone reaches the state of the next.
//!
//! Privacy: events carry notification and clipboard content in memory only; nothing is logged
//! beyond state names.

use conduit_ffi::{
    ClipboardListener, ClipboardPushEvent, ConduitClient, ConduitError, LanEndpoint, NotificationEvent,
    NotificationListener, SessionListener, SessionSnapshot, TelemetryListener, TelemetryUpdate, TransportMode,
    UsbCable, UsbPolicy, COMPANION_PORT,
};
use gtk::glib;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

/// One event from the core, delivered on the GLib main loop in arrival order.
#[derive(Clone)]
pub enum HubEvent {
    Session(SessionSnapshot),
    /// Whose phone is on the USB cable (the active one, another one, several, none).
    UsbCable(UsbCable),
    Telemetry(TelemetryUpdate),
    Notification(NotificationEvent),
    /// Phone clipboard change (content stays in memory; `Debug` of the payload is redacted).
    Clipboard(ClipboardPushEvent),
    /// A client was installed (`true`) or detached (`false`). Delivered at once, not queued:
    /// when `detach` returns, every subscriber has let go of the old client.
    ClientChanged(bool),
    /// Another phone (or none) is the active one from now on: drop everything that belongs to
    /// the previous one. Comes after `ClientChanged(false)` and before the next client exists.
    PhoneChanged,
}

/// Forwards every core listener into the hub channel, tagged with its client's generation.
/// `try_send` on an unbounded channel never blocks the core's worker thread.
struct ChannelListener {
    tx: async_channel::Sender<(u64, HubEvent)>,
    generation: u64,
}

impl ChannelListener {
    fn send(&self, ev: HubEvent) {
        let _ = self.tx.try_send((self.generation, ev));
    }
}

/// Sessions of different clients never share an epoch: each client counts from 1, and a page
/// that loads "once per epoch" must load again for another phone.
fn global_epoch(generation: u64, epoch: u64) -> u64 {
    if epoch == 0 {
        0
    } else {
        (generation << 32) | (epoch & 0xFFFF_FFFF)
    }
}

impl SessionListener for ChannelListener {
    fn on_session(&self, mut snapshot: SessionSnapshot) {
        snapshot.epoch = global_epoch(self.generation, snapshot.epoch);
        self.send(HubEvent::Session(snapshot));
    }
}

impl TelemetryListener for ChannelListener {
    fn on_update(&self, update: TelemetryUpdate) {
        self.send(HubEvent::Telemetry(update));
    }
}

impl NotificationListener for ChannelListener {
    fn on_event(&self, event: NotificationEvent) {
        self.send(HubEvent::Notification(event));
    }
}

impl ClipboardListener for ChannelListener {
    fn on_clipboard(&self, event: ClipboardPushEvent) {
        self.send(HubEvent::Clipboard(event));
    }
}

/// `call`, unless the client it runs on is replaced first.
async fn until_gone<T>(
    mut gone: tokio::sync::watch::Receiver<()>,
    call: impl Future<Output = Result<T, ConduitError>>,
) -> Result<T, ConduitError> {
    let mut call = std::pin::pin!(call);
    let mut gone = std::pin::pin!(gone.changed());
    std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(r) = call.as_mut().poll(cx) {
            return std::task::Poll::Ready(r);
        }
        gone.as_mut().poll(cx).map(|_| Err(ConduitError::NotConnected))
    })
    .await
}

/// Parameters for building a client. The secret is moved in and wiped when dropped.
pub struct ClientConfig {
    pub secret: zeroize::Zeroizing<Vec<u8>>,
    pub adb_path: Option<String>,
    /// Which USB serials are this phone's and which belong to others.
    pub usb_policy: UsbPolicy,
    pub transport_mode: TransportMode,
    pub hide_sensitive_apps: bool,
    pub clipboard_autosync: bool,
    /// Initial dial list (usually empty: `session::recompute_endpoints` pushes it once known).
    pub lan_endpoints: Vec<LanEndpoint>,
}

/// Registration handle returned by [`ClientHub::subscribe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubscriberId(u64);

type Subscriber = Rc<dyn Fn(&HubEvent)>;

/// The hub's event queue: only events of the current client come out.
pub struct EventReceiver {
    rx: async_channel::Receiver<(u64, HubEvent)>,
    generation: Rc<Cell<u64>>,
}

impl EventReceiver {
    pub async fn recv(&self) -> Result<HubEvent, async_channel::RecvError> {
        loop {
            let (generation, ev) = self.rx.recv().await?;
            if generation == self.generation.get() {
                return Ok(ev);
            }
        }
    }
}

/// What a call or a dialog says when the phone it was meant for is no longer the active one.
pub const SWITCHED: &str = "Not done: Conduit switched to another phone";

/// The phone something was started for. Whatever waits for the user (a dialog, a file chooser, a
/// drop) or for slow work before it touches the phone takes one of these first
/// ([`ClientHub::for_this_phone`]) and acts only while [`is_current`](Self::is_current): the
/// answer, the path and the adb serial are about that phone, never about the one that is active
/// by then. A new client for the same phone changes nothing here, unlike
/// [`ClientHub::generation`].
#[derive(Clone)]
pub struct ForPhone {
    current: Rc<Cell<u64>>,
    phone: u64,
}

impl ForPhone {
    pub fn is_current(&self) -> bool {
        self.current.get() == self.phone
    }

    /// Waits for `answer` on the main loop, then hands it to `act`, unless another phone became
    /// the active one in between.
    pub fn when<T: 'static>(&self, answer: impl Future<Output = T> + 'static, act: impl FnOnce(T) + 'static) {
        let phone = self.clone();
        glib::spawn_future_local(async move {
            let got = answer.await;
            if phone.is_current() {
                act(got);
            } else {
                log::info!("an answer about the previous phone was dropped");
            }
        });
    }
}

pub struct ClientHub {
    runtime: tokio::runtime::Runtime,
    client: RefCell<Option<Arc<ConduitClient>>>,
    cancels: RefCell<Vec<Box<dyn Fn()>>>,
    tx: async_channel::Sender<(u64, HubEvent)>,
    rx: RefCell<Option<async_channel::Receiver<(u64, HubEvent)>>>,
    subscribers: RefCell<Vec<(u64, Subscriber)>>,
    next_id: Cell<u64>,
    /// Bumped whenever the current client changes (see the module docs). A client build that
    /// finishes for an older generation is discarded.
    generation: Rc<Cell<u64>>,
    /// Bumped by every `PhoneChanged`, before anyone hears of it (see [`ForPhone`]).
    phone: Rc<Cell<u64>>,
    /// Replaced with every generation: calls still running for the previous client end at once.
    gone: RefCell<tokio::sync::watch::Sender<()>>,
}

impl ClientHub {
    pub fn new() -> std::io::Result<Rc<Self>> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("conduit-gtk")
            .enable_all()
            .build()?;
        let (tx, rx) = async_channel::unbounded();
        Ok(Rc::new(Self {
            runtime,
            client: RefCell::new(None),
            cancels: RefCell::new(Vec::new()),
            tx,
            rx: RefCell::new(Some(rx)),
            subscribers: RefCell::new(Vec::new()),
            next_id: Cell::new(1),
            generation: Rc::new(Cell::new(0)),
            phone: Rc::new(Cell::new(0)),
            gone: RefCell::new(tokio::sync::watch::Sender::new(())),
        }))
    }

    /// The hub's runtime, for feature code that runs its own async work (adb, scrcpy, FUSE).
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    /// The current client, if any. Clone the `Arc` only for the duration of a call.
    pub fn client(&self) -> Option<Arc<ConduitClient>> {
        self.client.borrow().clone()
    }

    pub fn has_client(&self) -> bool {
        self.client.borrow().is_some()
    }

    /// Takes the event receiver once; `app.rs` drains it with [`ClientHub::dispatch`].
    pub fn take_receiver(&self) -> Option<EventReceiver> {
        let rx = self.rx.borrow_mut().take()?;
        Some(EventReceiver { rx, generation: Rc::clone(&self.generation) })
    }

    /// Identifies the current client: work that outlives a phone switch compares it.
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// The active phone, for work that acts on it later.
    pub fn for_this_phone(&self) -> ForPhone {
        ForPhone { current: Rc::clone(&self.phone), phone: self.phone.get() }
    }

    /// Registers a main-thread observer of every [`HubEvent`].
    pub fn subscribe(&self, f: impl Fn(&HubEvent) + 'static) -> SubscriberId {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let f: Subscriber = Rc::new(f);
        self.subscribers.borrow_mut().push((id, f));
        SubscriberId(id)
    }

    #[allow(dead_code)] // Part of the subscription API; pages currently live as long as the app.
    pub fn unsubscribe(&self, id: SubscriberId) {
        self.subscribers.borrow_mut().retain(|(i, _)| *i != id.0);
    }

    /// Delivers `ev` to every subscriber (called by the app's drain loop).
    pub fn dispatch(&self, ev: &HubEvent) {
        if matches!(ev, HubEvent::PhoneChanged) {
            self.phone.set(self.phone.get().wrapping_add(1));
        }
        let subs: Vec<Subscriber> = self.subscribers.borrow().iter().map(|(_, f)| Rc::clone(f)).collect();
        for f in subs {
            f(ev);
        }
    }

    /// Runs `fut` on the hub runtime and hands its output to `done` on the main loop.
    pub fn spawn<T, Fut>(&self, fut: Fut, done: impl FnOnce(T) + 'static)
    where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        glib::spawn_future_local(async move {
            if let Ok(v) = rx.await {
                done(v);
            }
        });
    }

    /// Runs blocking work (D-Bus secret store, file writes) on the runtime's blocking pool.
    pub fn spawn_blocking<T>(&self, f: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static)
    where
        T: Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn_blocking(move || {
            let _ = tx.send(f());
        });
        glib::spawn_future_local(async move {
            if let Ok(v) = rx.await {
                done(v);
            }
        });
    }

    /// Calls an async client method on the runtime. Without a client, `done` gets
    /// `Err(NotConnected)` on the next main-loop turn; so it does when the client is replaced
    /// before the answer (which would be about another phone).
    pub fn call<T, F, Fut>(&self, f: F, done: impl FnOnce(Result<T, ConduitError>) + 'static)
    where
        T: Send + 'static,
        F: FnOnce(Arc<ConduitClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, ConduitError>> + Send + 'static,
    {
        match self.client() {
            Some(c) => {
                let (generation, now) = (self.generation.get(), Rc::clone(&self.generation));
                self.spawn(until_gone(self.gone.borrow().subscribe(), f(c)), move |r| {
                    done(if now.get() == generation { r } else { Err(ConduitError::NotConnected) });
                });
            }
            None => {
                glib::idle_add_local_once(move || done(Err(ConduitError::NotConnected)));
            }
        }
    }

    /// Awaitable form of [`ClientHub::call`] for `glib::spawn_future_local` code: the work runs on
    /// the hub runtime, the returned future resolves on the main loop.
    pub fn request<T, F, Fut>(&self, f: F) -> impl Future<Output = Result<T, ConduitError>> + 'static
    where
        T: Send + 'static,
        F: FnOnce(Arc<ConduitClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, ConduitError>> + Send + 'static,
    {
        let rx = self.client().map(|c| {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let answer = until_gone(self.gone.borrow().subscribe(), f(c));
            self.runtime.spawn(async move {
                let _ = tx.send(answer.await);
            });
            rx
        });
        let (generation, now) = (self.generation.get(), Rc::clone(&self.generation));
        async move {
            match rx {
                Some(rx) => match rx.await {
                    Ok(r) if now.get() == generation => r,
                    _ => Err(ConduitError::NotConnected),
                },
                None => Err(ConduitError::NotConnected),
            }
        }
    }

    /// Awaitable form of [`ClientHub::spawn`]: `None` only if the runtime dropped the task.
    pub fn run<T, Fut>(&self, fut: Fut) -> impl Future<Output = Option<T>> + 'static
    where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let _ = tx.send(fut.await);
        });
        async move { rx.await.ok() }
    }

    /// Fire-and-forget variant of [`ClientHub::call`]; failures are returned to `on_err` only.
    pub fn call_quiet<F, Fut>(&self, f: F, on_err: impl FnOnce(ConduitError) + 'static)
    where
        F: FnOnce(Arc<ConduitClient>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), ConduitError>> + Send + 'static,
    {
        self.call(f, move |r| {
            if let Err(e) = r {
                on_err(e);
            }
        });
    }

    /// Builds a client off the main thread, subscribes every feed and connects. `done` receives
    /// `Ok(())` once the client is installed, or the creation error. A build that was overtaken
    /// by `detach` or another `start` is dropped, and its `done` never runs.
    pub fn start(self: &Rc<Self>, cfg: ClientConfig, done: impl FnOnce(Result<(), ConduitError>) + 'static) {
        self.reset();
        let generation = self.generation.get();
        let this = Rc::clone(self);
        self.spawn_blocking(
            move || build_client(cfg),
            move |res: Result<(Arc<ConduitClient>, bool), ConduitError>| match res {
                Ok((client, autosync)) => {
                    if this.generation.get() != generation {
                        return this.retire(client);
                    }
                    this.install(client, autosync);
                    done(Ok(()));
                }
                Err(e) if this.generation.get() == generation => done(Err(e)),
                Err(_) => {}
            },
        );
    }

    /// Makes `client` the current one: a fresh one from [`start`](Self::start), or one that was
    /// detached a moment ago and is still connected (switching back before it was retired).
    pub fn install(&self, client: Arc<ConduitClient>, autosync: bool) {
        self.reset();
        let l = Arc::new(ChannelListener { tx: self.tx.clone(), generation: self.generation.get() });
        let mut cancels: Vec<Box<dyn Fn()>> = Vec::new();
        let s = client.subscribe_session(l.clone());
        cancels.push(Box::new(move || s.cancel()));
        let cable = Arc::clone(&l);
        let u = client.subscribe_usb_cable(move |c| cable.send(HubEvent::UsbCable(c)));
        cancels.push(Box::new(move || u.cancel()));
        let t = client.subscribe_telemetry(l.clone());
        cancels.push(Box::new(move || t.cancel()));
        let n = client.subscribe_notifications(l.clone());
        cancels.push(Box::new(move || n.cancel()));
        let c = client.subscribe_clipboard(l);
        cancels.push(Box::new(move || c.cancel()));
        client.set_clipboard_autosync(autosync);
        *self.cancels.borrow_mut() = cancels;
        client.connect();
        *self.client.borrow_mut() = Some(client);
        self.dispatch(&HubEvent::ClientChanged(true));
        log::info!("client created");
    }

    /// Forgets the current client at once: from here on there is none, and nothing it still
    /// delivers or answers is seen. It keeps running for the caller, who lets the features
    /// finish with it (PC Mode restores the phone's settings through its bridge) and then hands
    /// it to [`retire`](Self::retire).
    pub fn detach(&self) -> Option<Arc<ConduitClient>> {
        self.next_generation();
        for cancel in self.cancels.borrow_mut().drain(..) {
            cancel();
        }
        let client = self.client.borrow_mut().take()?;
        client.set_clipboard_autosync(false);
        self.dispatch(&HubEvent::ClientChanged(false));
        Some(client)
    }

    fn next_generation(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.gone.replace(tokio::sync::watch::Sender::new(()));
    }

    /// Shuts a detached client down and drops it (R-01).
    pub fn retire(&self, client: Arc<ConduitClient>) {
        client.shutdown();
        self.drop_client_off_main(client);
        log::info!("client shut down");
    }

    /// Detaches and retires the client. Idempotent.
    pub fn reset(&self) {
        if let Some(c) = self.detach() {
            self.retire(c);
        }
    }

    /// The client's `Drop` stops its runtime; do it on the blocking pool so the GTK thread never
    /// waits on it even if an in-flight call still holds a reference.
    fn drop_client_off_main(&self, c: Arc<ConduitClient>) {
        self.runtime.spawn_blocking(move || drop(c));
    }

    pub fn connect(&self) {
        if let Some(c) = self.client() {
            c.connect();
        }
    }

    pub fn disconnect(&self) {
        if let Some(c) = self.client() {
            c.disconnect();
        }
    }

    pub fn set_transport_mode(&self, mode: TransportMode) {
        if let Some(c) = self.client() {
            c.set_transport_mode(mode);
        }
    }

    pub fn set_hide_sensitive_apps(&self, hide: bool) {
        if let Some(c) = self.client() {
            c.set_hide_sensitive_apps(hide);
        }
    }

    pub fn set_clipboard_autosync(&self, on: bool) {
        if let Some(c) = self.client() {
            c.set_clipboard_autosync(on);
        }
    }

    /// See `ConduitClient::set_route_hold` (scrcpy over the Wi-Fi ADB bridge).
    pub fn set_route_hold(&self, hold: bool) {
        if let Some(c) = self.client() {
            c.set_route_hold(hold);
        }
    }

    /// Pushes the dial list (ordered and validated by `conduit_platform::lan::order_endpoints`).
    pub fn set_lan_endpoints(&self, endpoints: Vec<LanEndpoint>) {
        if let Some(c) = self.client() {
            if let Err(e) = c.set_lan_endpoints(endpoints) {
                log::warn!("LAN endpoints rejected: {e}");
            }
        }
    }

    /// What is known about USB serials changed (a phone was paired, unpaired or proven).
    pub fn set_usb_policy(&self, policy: UsbPolicy) {
        if let Some(c) = self.client() {
            c.set_usb_policy(policy);
        }
    }

    /// The network changed or the computer woke up: test the session, or dial again at once.
    pub fn probe_now(&self) {
        if let Some(c) = self.client() {
            c.probe_now();
        }
    }

    /// Stops everything synchronously at quit. The features have their own way out
    /// (`GApplication::shutdown`), so they are not told.
    pub fn shutdown(&self) {
        self.next_generation();
        for cancel in self.cancels.borrow_mut().drain(..) {
            cancel();
        }
        let client = self.client.borrow_mut().take();
        if let Some(c) = client {
            self.retire(c);
        }
    }
}

impl Drop for ClientHub {
    fn drop(&mut self) {
        if let Some(c) = self.client.get_mut().take() {
            c.shutdown();
        }
    }
}

/// Runs on the blocking pool: `ConduitClient::new` builds a runtime and spawns the adb watcher.
fn build_client(cfg: ClientConfig) -> Result<(Arc<ConduitClient>, bool), ConduitError> {
    let ClientConfig {
        secret,
        adb_path,
        usb_policy,
        transport_mode,
        hide_sensitive_apps,
        clipboard_autosync,
        lan_endpoints,
    } = cfg;
    let client = ConduitClient::for_phone(secret, COMPANION_PORT, adb_path, usb_policy)?;
    client.set_transport_mode(transport_mode);
    client.set_hide_sensitive_apps(hide_sensitive_apps);
    if !lan_endpoints.is_empty() {
        if let Err(e) = client.set_lan_endpoints(lan_endpoints) {
            log::warn!("LAN endpoints rejected: {e}");
        }
    }
    Ok((client, clipboard_autosync))
}

/// Short user-facing text for a core error (no content, no secrets).
pub fn error_text(e: &ConduitError) -> String {
    match e {
        ConduitError::NotConnected => "Phone not connected".to_owned(),
        ConduitError::Timeout => "The phone didn't answer in time".to_owned(),
        ConduitError::Remote { status: 404 } => "The phone app doesn't support this yet; update Conduit on the phone".to_owned(),
        ConduitError::Remote { status: 503 } => "The phone's service isn't ready".to_owned(),
        ConduitError::PermissionDenied { .. } => "The phone refused: permission missing or code mismatch".to_owned(),
        ConduitError::FocusRequired => "Open Conduit on the phone and try again".to_owned(),
        ConduitError::StorageFull => "Not enough free space".to_owned(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_texts_are_plain() {
        assert_eq!(error_text(&ConduitError::NotConnected), "Phone not connected");
        assert!(error_text(&ConduitError::Remote { status: 404 }).contains("update Conduit"));
        assert!(error_text(&ConduitError::Remote { status: 500 }).contains("500"));
    }

    /// A pretend phone and a client of it (loopback, no adb).
    fn mock(model: &str, secret: &[u8]) -> (conduit_e2e::MockPhone, impl Fn() -> Arc<ConduitClient>) {
        let phone = conduit_e2e::MockPhone::start_as(model, secret).expect("mock phone");
        let (port, secret) = (phone.port(), secret.to_vec());
        (phone, move || ConduitClient::new(secret.clone(), port, None, None).expect("client"))
    }

    /// Everything the hub delivered, with the model of the phone that was current by then.
    #[derive(Default)]
    struct Seen {
        current: Cell<&'static str>,
        /// Models named by a session, and the batteries: (current, what the event said).
        models: RefCell<Vec<(&'static str, String)>>,
        batteries: RefCell<Vec<(&'static str, u8)>>,
        notes: RefCell<Vec<(&'static str, String)>>,
    }

    /// A phone switch as `session::switch_to` does it, over and over and mostly before the
    /// previous one is done: whatever the hub delivers belongs to the phone current at that
    /// moment, and the last one asked for is the one that ends up connected.
    #[test]
    fn fast_switches_never_mix_two_phones() {
        let context = glib::MainContext::new();
        let test = async {
            let hub = ClientHub::new().expect("hub");
            let (a, client_a) = mock("PhoneA", b"secret-of-phone-a-0123456789abcdef");
            let (b, client_b) = mock("PhoneB", b"secret-of-phone-b-0123456789abcdef");
            a.push_battery(conduit_e2e::battery(11, false));
            b.push_battery(conduit_e2e::battery(22, false));
            a.post_notification(conduit_e2e::chat_notification(1, "from a", "x"));
            b.post_notification(conduit_e2e::chat_notification(2, "from b", "x"));

            let seen = Rc::new(Seen::default());
            let s = Rc::clone(&seen);
            hub.subscribe(move |ev| match ev {
                HubEvent::Session(snap) => {
                    if let Some(p) = &snap.peer {
                        s.models.borrow_mut().push((s.current.get(), p.device_model.clone()));
                    }
                }
                HubEvent::Telemetry(TelemetryUpdate::Snapshot { snapshot }) => {
                    s.batteries.borrow_mut().push((s.current.get(), snapshot.battery.level_pct))
                }
                HubEvent::Telemetry(TelemetryUpdate::Battery { battery }) => {
                    s.batteries.borrow_mut().push((s.current.get(), battery.level_pct))
                }
                HubEvent::Notification(NotificationEvent::Synced { list }) => {
                    let keys = list.items.iter().map(|i| i.key.clone());
                    s.notes.borrow_mut().extend(keys.map(|k| (s.current.get(), k)));
                }
                _ => {}
            });
            let rx = hub.take_receiver().expect("receiver");
            let h = Rc::clone(&hub);
            let drain = glib::spawn_future_local(async move {
                while let Ok(ev) = rx.recv().await {
                    h.dispatch(&ev);
                }
            });

            let switch = |to: &'static str| {
                let left = hub.detach();
                seen.current.set(to);
                hub.dispatch(&HubEvent::PhoneChanged);
                hub.install(if to == "A" { client_a() } else { client_b() }, false);
                if let Some(old) = left {
                    hub.retire(old);
                }
            };
            let reached = |who: &'static str, pct: u8| {
                let seen = Rc::clone(&seen);
                async move {
                    for _ in 0..500 {
                        if seen.batteries.borrow().last() == Some(&(who, pct)) && seen.notes.borrow().iter().any(|n| n.0 == who) {
                            return true;
                        }
                        glib::timeout_future(std::time::Duration::from_millis(20)).await;
                    }
                    false
                }
            };
            switch("B");
            assert!(reached("B", 22).await, "phone b is connected");
            switch("A");
            assert!(reached("A", 11).await, "phone a is connected");
            // Pauses around the time a loopback handshake takes, so switches land in all of its
            // phases; an answer of the phone that was left is still on its way each time.
            type Answers = Vec<(&'static str, Result<String, ConduitError>)>;
            let answers: Rc<RefCell<Answers>> = Rc::default();
            for (i, pause) in [0u64, 1, 2, 4, 8, 15, 30, 60, 0, 3, 6, 12, 25, 50, 0, 0].iter().enumerate() {
                let to = if i % 2 == 0 { "B" } else { "A" };
                switch(to);
                glib::timeout_future(std::time::Duration::from_millis(*pause)).await;
                let (sink, asked) = (Rc::clone(&answers), to);
                hub.call(|c| async move { c.clip_get_text().await }, move |r| sink.borrow_mut().push((asked, r)));
            }
            assert_eq!(seen.current.get(), "A");
            assert!(reached("A", 11).await, "the last phone asked for is connected");
            // Stragglers would arrive by now.
            glib::timeout_future(std::time::Duration::from_millis(300)).await;
            assert!(seen.models.borrow().iter().all(|(now, said)| *said == format!("Phone{now}")), "a session of the other phone");
            assert!(seen.batteries.borrow().iter().all(|(now, pct)| *pct == if *now == "A" { 11 } else { 22 }));
            assert!(seen.notes.borrow().iter().all(|(now, key)| key.contains(if *now == "A" { "|1|" } else { "|2|" })));
            assert_eq!(answers.borrow().len(), 16, "every call was answered, if only with NotConnected");
            drain.abort();
            hub.shutdown();
            // Off the main context: a runtime must not be dropped inside async code.
            hub.spawn_blocking(move || drop((a, b)), |()| {});
        };
        context.with_thread_default(|| context.block_on(test)).expect("main context");
    }

    /// The user confirms a delete for phone A, but by then phone B is the active one: B must not
    /// be touched, although it has a file at the same path. A client that was only rebuilt for
    /// the same phone still gets the answer.
    #[test]
    fn a_confirmed_action_never_reaches_another_phone() {
        const DELETE: &str = "vfs.delete";
        let context = glib::MainContext::new();
        let test = async {
            let hub = ClientHub::new().expect("hub");
            let (a, client_a) = mock("PhoneA", b"secret-of-phone-a-0123456789abcdef");
            let (b, client_b) = mock("PhoneB", b"secret-of-phone-b-0123456789abcdef");
            let online = |hub: Rc<ClientHub>| async move {
                for _ in 0..500 {
                    if hub.request(|c| async move { c.clip_get_text().await }).await.is_ok() {
                        return;
                    }
                    glib::timeout_future(std::time::Duration::from_millis(10)).await;
                }
                panic!("no session");
            };
            // As the Delete dialog does it: bound when it opens, answered later.
            let ask = |hub: &Rc<ClientHub>| {
                let (yes, answer) = async_channel::bounded::<()>(1);
                let (h, ran) = (Rc::clone(hub), Rc::new(Cell::new(false)));
                let done = Rc::clone(&ran);
                hub.for_this_phone().when(async move { answer.recv().await }, move |_| {
                    h.call(|c| async move { c.vfs_delete("/DCIM/photo.jpg".into(), false).await }, move |_| done.set(true));
                });
                (yes, ran)
            };
            let settle = || glib::timeout_future(std::time::Duration::from_millis(200));

            hub.install(client_a(), false);
            online(Rc::clone(&hub)).await;
            let (yes, ran) = ask(&hub);
            let bound = hub.for_this_phone();
            // The same phone, a new client.
            hub.install(client_a(), false);
            online(Rc::clone(&hub)).await;
            assert!(bound.is_current());
            yes.send(()).await.expect("answer");
            settle().await;
            assert!(ran.get(), "the phone it was asked about gets it");
            assert!(a.with_state(|s| s.methods.iter().any(|m| m == DELETE)));

            let (yes, ran) = ask(&hub);
            let old = hub.detach().expect("client");
            hub.dispatch(&HubEvent::PhoneChanged);
            hub.install(client_b(), false);
            hub.retire(old);
            online(Rc::clone(&hub)).await;
            assert!(!bound.is_current());
            yes.send(()).await.expect("answer");
            settle().await;
            assert!(!ran.get());
            assert!(!b.with_state(|s| s.methods.iter().any(|m| m == DELETE)), "the other phone was asked to delete");
            hub.shutdown();
            hub.spawn_blocking(move || drop((a, b)), |()| {});
        };
        context.with_thread_default(|| context.block_on(test)).expect("main context");
    }

    /// A client that was still being built when the user switched again is thrown away.
    #[test]
    fn an_overtaken_start_never_becomes_the_client() {
        let context = glib::MainContext::new();
        let test = async {
            let hub = ClientHub::new().expect("hub");
            // Wi-Fi only without an address: nothing is ever dialled.
            let cfg = |hide| ClientConfig {
                secret: zeroize::Zeroizing::new(vec![7; 32]),
                adb_path: None,
                usb_policy: UsbPolicy::default(),
                transport_mode: TransportMode::WifiOnly,
                hide_sensitive_apps: hide,
                clipboard_autosync: false,
                lan_endpoints: Vec::new(),
            };
            let done: Rc<RefCell<Vec<u8>>> = Rc::default();
            for (n, hide) in [(1, false), (2, false), (3, true)] {
                let done = Rc::clone(&done);
                hub.start(cfg(hide), move |r| {
                    assert!(r.is_ok());
                    done.borrow_mut().push(n);
                });
            }
            for _ in 0..200 {
                glib::timeout_future(std::time::Duration::from_millis(10)).await;
                if !done.borrow().is_empty() {
                    break;
                }
            }
            glib::timeout_future(std::time::Duration::from_millis(200)).await;
            assert_eq!(*done.borrow(), vec![3]);
            assert!(hub.client().expect("client").hide_sensitive_apps());
            hub.shutdown();
        };
        context.with_thread_default(|| context.block_on(test)).expect("main context");
    }

    #[test]
    fn build_client_offline_applies_settings() {
        let cfg = ClientConfig {
            secret: zeroize::Zeroizing::new(vec![7; 32]),
            adb_path: None,
            usb_policy: UsbPolicy::default(),
            transport_mode: TransportMode::WifiOnly,
            hide_sensitive_apps: false,
            clipboard_autosync: false,
            lan_endpoints: vec![LanEndpoint { host: "192.168.1.50".into(), port: COMPANION_PORT }],
        };
        let (c, autosync) = build_client(cfg).expect("client");
        assert!(!autosync);
        assert_eq!(c.transport_mode(), TransportMode::WifiOnly);
        assert!(!c.hide_sensitive_apps());
        c.shutdown();
        let short = ClientConfig {
            secret: zeroize::Zeroizing::new(vec![1; 4]),
            adb_path: None,
            usb_policy: UsbPolicy::default(),
            transport_mode: TransportMode::Auto,
            hide_sensitive_apps: true,
            clipboard_autosync: false,
            lan_endpoints: vec![],
        };
        assert!(build_client(short).is_err());
    }
}
