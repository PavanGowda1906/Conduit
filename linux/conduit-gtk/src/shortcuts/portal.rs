//! System-wide hot keys through `org.freedesktop.portal.GlobalShortcuts` (zbus, on the tokio
//! runtime), the Wayland-correct replacement for macOS Carbon hot keys.
//!
//! One worker task owns the D-Bus connection. [`PortalClient::bind`] replaces the bound set: the
//! old session is closed and, for a non-empty set, a new session binds exactly those shortcuts,
//! so only the active scope's keys are ever registered. Rapid changes are coalesced (only the
//! latest set is bound). Results come back as [`PortalEvent`]s on an `async_channel` the GTK side
//! reads on the main loop.
//!
//! Honest fallback: without a session bus, or when the running portal has no GlobalShortcuts
//! interface (GNOME before 47, wlroots portals, X11 sessions), the worker reports
//! [`PortalStatus::Unavailable`] and ignores bind requests. Compositors may also ignore the
//! preferred trigger: Hyprland lists the shortcuts and the user binds keys in `hyprland.conf`.
//!
//! Nothing here logs shortcut payloads beyond ids and counts.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::sync::mpsc;
use zbus::zvariant::{self, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::Connection;

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const GS_IFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";
const REGISTRY_IFACE: &str = "org.freedesktop.host.portal.Registry";

const CREATE_TIMEOUT: Duration = Duration::from_secs(30);
/// Binding may show a confirmation dialog (GNOME, KDE): give the user time.
const BIND_TIMEOUT: Duration = Duration::from_secs(180);

/// One shortcut to register.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalShortcut {
    /// The action id (`mirror.back`), echoed back in `Activated`.
    pub id: String,
    pub description: String,
    /// `CTRL+ALT+b` (xdg shortcuts spec), a hint the compositor may ignore.
    pub preferred_trigger: Option<String>,
}

/// What the compositor actually bound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundShortcut {
    pub id: String,
    /// The compositor's description of the assigned keys, if it reports one.
    pub trigger_description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalStatus {
    /// Still connecting to the portal.
    Probing,
    /// No session bus, or no GlobalShortcuts interface: global hot keys cannot work here.
    Unavailable(String),
    /// Available; nothing bound (no Mirror / PC Mode scope active).
    Idle,
    /// Waiting for the bind (and maybe a confirmation dialog).
    Binding,
    /// The active scope's shortcuts are registered.
    Bound { count: usize },
    /// The user dismissed the confirmation dialog.
    Declined,
    /// The portal returned an error.
    Failed(String),
}

impl PortalStatus {
    /// One line for the Settings editor.
    pub fn message(&self) -> String {
        match self {
            PortalStatus::Probing => "Asking the desktop…".to_owned(),
            PortalStatus::Unavailable(why) => format!(
                "Not available: {why}. Shortcuts for the phone's screen and PC Mode need the Global Shortcuts portal \
                 (xdg-desktop-portal-hyprland, -kde, or -gnome 47 and later)."
            ),
            PortalStatus::Idle => "Ready. Used only while the phone's screen or PC Mode is open.".to_owned(),
            PortalStatus::Binding => "Registering with the desktop…".to_owned(),
            PortalStatus::Bound { count } => format!("{count} shortcut(s) registered with the desktop"),
            PortalStatus::Declined => "The desktop's confirmation was dismissed; nothing is registered".to_owned(),
            PortalStatus::Failed(why) => format!("The desktop refused the shortcuts: {why}"),
        }
    }

    pub fn is_usable(&self) -> bool {
        !matches!(self, PortalStatus::Unavailable(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortalEvent {
    Status(PortalStatus),
    /// The bound set after a successful bind.
    Bound(Vec<BoundShortcut>),
    /// A shortcut fired (by id).
    Activated(String),
}

enum Command {
    Bind(Vec<PortalShortcut>),
    Shutdown,
}

/// Handle to the worker task. Dropping it stops the worker (and closes the session).
pub struct PortalClient {
    tx: mpsc::UnboundedSender<Command>,
}

impl PortalClient {
    /// Starts the worker on `rt`. `app_id` (`io.conduit.Conduit`) is registered with the host
    /// portal registry when the portal supports it, so the desktop can name the app.
    pub fn start(rt: &tokio::runtime::Handle, app_id: Option<String>) -> (PortalClient, async_channel::Receiver<PortalEvent>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = async_channel::unbounded();
        rt.spawn(worker(app_id, rx, ev_tx));
        (PortalClient { tx }, ev_rx)
    }

    /// Replaces the registered set. An empty set releases every shortcut.
    pub fn bind(&self, shortcuts: Vec<PortalShortcut>) {
        let _ = self.tx.send(Command::Bind(shortcuts));
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

impl Drop for PortalClient {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

#[derive(Debug)]
enum PortalError {
    Bus(zbus::Error),
    Variant(zvariant::Error),
    Timeout,
    Declined,
    Response(u32),
    NoResponse,
}

impl std::fmt::Display for PortalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PortalError::Bus(e) => write!(f, "{e}"),
            PortalError::Variant(e) => write!(f, "{e}"),
            PortalError::Timeout => f.write_str("no answer from the portal"),
            PortalError::Declined => f.write_str("declined"),
            PortalError::Response(code) => write!(f, "response code {code}"),
            PortalError::NoResponse => f.write_str("the request ended without a response"),
        }
    }
}

impl std::error::Error for PortalError {}

impl From<zbus::Error> for PortalError {
    fn from(e: zbus::Error) -> Self {
        PortalError::Bus(e)
    }
}

impl From<zvariant::Error> for PortalError {
    fn from(e: zvariant::Error) -> Self {
        PortalError::Variant(e)
    }
}

/// `BindShortcuts` results (`a{sv}`).
#[derive(Debug, Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
struct BindResults {
    shortcuts: Option<Vec<(String, ShortcutInfo)>>,
}

#[derive(Debug, Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
struct ShortcutInfo {
    #[allow(dead_code)]
    description: Option<String>,
    trigger_description: Option<String>,
}

struct Worker {
    conn: Connection,
    /// Unique bus name escaped for request / session paths (`:1.42` -> `1_42`).
    sender: String,
    session: Option<OwnedObjectPath>,
    counter: u64,
    /// The app id the host registry refused (no installed `.desktop` file), for the failure hint.
    unregistered: Option<String>,
    events: async_channel::Sender<PortalEvent>,
}

async fn worker(
    app_id: Option<String>,
    mut rx: mpsc::UnboundedReceiver<Command>,
    events: async_channel::Sender<PortalEvent>,
) {
    let _ = events.send(PortalEvent::Status(PortalStatus::Probing)).await;
    let conn = match Connection::session().await {
        Ok(c) => c,
        Err(e) => {
            log::info!("global shortcuts: no session bus ({e})");
            let _ = events.send(PortalEvent::Status(PortalStatus::Unavailable("no D-Bus session bus".into()))).await;
            return drain(rx).await;
        }
    };
    let mut unregistered = None;
    if let Some(app_id) = app_id {
        if !register_app_id(&conn, &app_id).await {
            unregistered = Some(app_id);
        }
    }
    let gs = match zbus::Proxy::new(&conn, DEST, PATH, GS_IFACE).await {
        Ok(p) => p,
        Err(e) => return unavailable(&events, rx, &e.to_string()).await,
    };
    if let Err(e) = gs.get_property::<u32>("version").await {
        log::info!("global shortcuts: portal interface missing ({e})");
        return unavailable(&events, rx, "this desktop's portal has no Global Shortcuts interface").await;
    }
    let mut activated = match gs.receive_signal("Activated").await {
        Ok(s) => s,
        Err(e) => return unavailable(&events, rx, &e.to_string()).await,
    };
    let sender = conn
        .unique_name()
        .map(|n| n.as_str().trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let mut w = Worker { conn, sender, session: None, counter: 0, unregistered, events };
    let _ = w.events.send(PortalEvent::Status(PortalStatus::Idle)).await;

    loop {
        tokio::select! {
            cmd = rx.recv() => {
                let Some(Command::Bind(mut list)) = cmd else { break };
                // Coalesce: only the latest set matters.
                let mut stop = false;
                while let Ok(next) = rx.try_recv() {
                    match next {
                        Command::Bind(l) => list = l,
                        Command::Shutdown => stop = true,
                    }
                }
                if stop {
                    break;
                }
                w.rebind(&gs, list).await;
            }
            msg = activated.next() => {
                let Some(msg) = msg else { break };
                let Ok((session, id, _ts, _opts)) =
                    msg.body().deserialize::<(OwnedObjectPath, String, u64, HashMap<String, OwnedValue>)>()
                else {
                    continue;
                };
                if w.session.as_ref() == Some(&session) {
                    let _ = w.events.send(PortalEvent::Activated(id)).await;
                }
            }
        }
    }
    w.close_session().await;
}

async fn unavailable(
    events: &async_channel::Sender<PortalEvent>,
    rx: mpsc::UnboundedReceiver<Command>,
    why: &str,
) {
    let _ = events.send(PortalEvent::Status(PortalStatus::Unavailable(why.to_owned()))).await;
    drain(rx).await;
}

/// Keeps the channel open (bind requests are ignored) until shutdown.
async fn drain(mut rx: mpsc::UnboundedReceiver<Command>) {
    while let Some(cmd) = rx.recv().await {
        if matches!(cmd, Command::Shutdown) {
            break;
        }
    }
}

/// Names the app for host (unsandboxed) clients, which portals such as
/// xdg-desktop-portal-hyprland require before binding. The registry only accepts an app id whose
/// `.desktop` file is installed. Returns whether the id is registered (older portals without
/// the registry count as registered: they identify host apps their own way).
async fn register_app_id(conn: &Connection, app_id: &str) -> bool {
    let Ok(proxy) = zbus::Proxy::new(conn, DEST, PATH, REGISTRY_IFACE).await else { return true };
    let options: HashMap<&str, Value<'_>> = HashMap::new();
    match proxy.call_method("Register", &(app_id, options)).await {
        Ok(_) => true,
        Err(zbus::Error::MethodError(name, _, _)) if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" => true,
        Err(e) => {
            log::info!("global shortcuts: app id not registered ({e})");
            false
        }
    }
}

impl Worker {
    fn token(&mut self, kind: &str) -> String {
        self.counter += 1;
        format!("conduit_{kind}_{}_{}", std::process::id(), self.counter)
    }

    async fn status(&self, s: PortalStatus) {
        let _ = self.events.send(PortalEvent::Status(s)).await;
    }

    async fn rebind(&mut self, gs: &zbus::Proxy<'_>, list: Vec<PortalShortcut>) {
        self.close_session().await;
        if list.is_empty() {
            self.status(PortalStatus::Idle).await;
            return;
        }
        self.status(PortalStatus::Binding).await;
        match self.bind(gs, &list).await {
            Ok(bound) => {
                log::info!("global shortcuts: {} bound", bound.len());
                self.status(PortalStatus::Bound { count: bound.len() }).await;
                let _ = self.events.send(PortalEvent::Bound(bound)).await;
            }
            Err(PortalError::Declined) => {
                self.close_session().await;
                self.status(PortalStatus::Declined).await;
            }
            Err(e) => {
                log::warn!("global shortcuts: bind failed ({e})");
                self.close_session().await;
                let why = match &self.unregistered {
                    Some(id) => format!(
                        "{e}. Install {id}.desktop (for example in ~/.local/share/applications) so the desktop \
                         can identify Conduit, then restart Conduit"
                    ),
                    None => e.to_string(),
                };
                self.status(PortalStatus::Failed(why)).await;
            }
        }
    }

    async fn bind(&mut self, gs: &zbus::Proxy<'_>, list: &[PortalShortcut]) -> Result<Vec<BoundShortcut>, PortalError> {
        // CreateSession: the session path is deterministic from the session token.
        let session_token = self.token("session");
        let session_path =
            ObjectPath::try_from(format!("{PATH}/session/{}/{session_token}", self.sender))?;
        let token = self.token("create");
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        options.insert("session_handle_token", Value::from(session_token.as_str()));
        self.request(gs, "CreateSession", &token, &(options,), CREATE_TIMEOUT).await?;
        self.session = Some(OwnedObjectPath::from(session_path.clone()));

        let shortcuts: Vec<(&str, HashMap<&str, Value<'_>>)> = list
            .iter()
            .map(|s| {
                let mut props: HashMap<&str, Value<'_>> = HashMap::new();
                props.insert("description", Value::from(s.description.as_str()));
                if let Some(t) = &s.preferred_trigger {
                    props.insert("preferred_trigger", Value::from(t.as_str()));
                }
                (s.id.as_str(), props)
            })
            .collect();
        let token = self.token("bind");
        let mut options: HashMap<&str, Value<'_>> = HashMap::new();
        options.insert("handle_token", Value::from(token.as_str()));
        let msg = self
            .request(gs, "BindShortcuts", &token, &(session_path, shortcuts, "", options), BIND_TIMEOUT)
            .await?;
        let (_, results) = msg.body().deserialize::<(u32, BindResults)>()?;
        let bound = match results.shortcuts {
            Some(list) => list
                .into_iter()
                .map(|(id, info)| BoundShortcut { id, trigger_description: info.trigger_description })
                .collect(),
            // Some portals answer without the list: assume the request went through.
            None => list.iter().map(|s| BoundShortcut { id: s.id.clone(), trigger_description: None }).collect(),
        };
        Ok(bound)
    }

    /// Calls `method` and waits for its Request's `Response` (subscribed before the call, so a
    /// fast answer is never missed). Returns the response message when the code is 0.
    async fn request<B>(
        &self,
        gs: &zbus::Proxy<'_>,
        method: &str,
        token: &str,
        body: &B,
        timeout: Duration,
    ) -> Result<zbus::Message, PortalError>
    where
        B: serde::Serialize + zvariant::DynamicType,
    {
        let path = ObjectPath::try_from(format!("{PATH}/request/{}/{token}", self.sender))?;
        let req = zbus::Proxy::new(&self.conn, DEST, path, REQUEST_IFACE).await?;
        let mut responses = req.receive_signal("Response").await?;
        gs.call_method(method, body).await?;
        let msg = tokio::time::timeout(timeout, responses.next())
            .await
            .map_err(|_| PortalError::Timeout)?
            .ok_or(PortalError::NoResponse)?;
        let (code, _) = msg.body().deserialize::<(u32, HashMap<String, OwnedValue>)>()?;
        match code {
            0 => Ok(msg),
            1 => Err(PortalError::Declined),
            other => Err(PortalError::Response(other)),
        }
    }

    async fn close_session(&mut self) {
        let Some(path) = self.session.take() else { return };
        if let Ok(proxy) = zbus::Proxy::new(&self.conn, DEST, path.into_inner(), SESSION_IFACE).await {
            let _ = proxy.call_method("Close", &()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_messages_are_honest() {
        assert!(PortalStatus::Unavailable("x".into()).message().starts_with("Not available: x."));
        assert!(!PortalStatus::Unavailable("x".into()).is_usable());
        assert!(PortalStatus::Idle.is_usable());
        assert!(PortalStatus::Bound { count: 4 }.message().starts_with('4'));
    }
}
