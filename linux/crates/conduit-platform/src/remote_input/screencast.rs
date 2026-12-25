//! The desktop's own screen sharing (`org.freedesktop.portal.ScreenCast`), for desktops where `grim`
//! can't take pictures: GNOME, KDE and others on Wayland.
//!
//! The desktop asks the user which monitor to share, in a window of its own; Conduit only waits for
//! the answer. With a yes comes a token that opens the same monitor again without a question. It is
//! good for one use, each answer brings the next one, and it is as good as the permission itself: it
//! is never logged and has no `Debug`.
//!
//! Every [`ScreenCast`] has a connection to the session bus of its own. The portal ends a session, and
//! takes its question off the screen, when the connection that asked goes away, so nothing is left
//! behind even when [`ScreenCast::close`] was never reached.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::Duration;

use futures_util::StreamExt;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, Message, MessageStream};
use zvariant::{ObjectPath, OwnedObjectPath, Value};

use crate::dbus::proxy;

const DEST: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
const REGISTRY: &str = "org.freedesktop.host.portal.Registry";

/// `AvailableSourceTypes` and `types`: a whole monitor.
const MONITOR: u32 = 1;
/// `AvailableCursorModes` and `cursor_mode`: the pointer is part of the picture.
const CURSOR_IN_PICTURE: u32 = 2;
/// `persist_mode`: until the user takes the permission back.
const PERSIST: u32 = 2;

/// What the portal answers by itself.
const PORTAL_WAIT: Duration = Duration::from_secs(20);
/// What it asks the user about.
const USER_WAIT: Duration = Duration::from_secs(180);

#[derive(Debug, thiserror::Error)]
pub enum CastError {
    #[error("the desktop's portal has no screen sharing")]
    Missing,
    #[error("the user said no")]
    Declined,
    #[error("the desktop ended the sharing")]
    Closed,
    #[error("nobody answered")]
    Timeout,
    #[error("the portal ended the request with code {0}")]
    Refused(u32),
    #[error("the portal shared nothing")]
    Nothing,
    #[error("D-Bus: {0}")]
    Bus(#[from] zbus::Error),
}

impl From<zvariant::Error> for CastError {
    fn from(e: zvariant::Error) -> Self {
        CastError::Bus(e.into())
    }
}

/// Where the shared picture comes from. The numbers are the desktop's coordinates, not pixels, and
/// some portals leave them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamPlace {
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    /// A monitor, not a window (some portals offer windows whatever they are asked for).
    pub monitor: bool,
}

/// The user said yes. No `Debug`: see the module docs about the token.
pub struct Cast {
    /// The PipeWire node with the pictures, on the connection `fd`.
    pub node: u32,
    pub fd: OwnedFd,
    pub place: StreamPlace,
    /// Opens the same monitor next time. `None`: the desktop will ask again.
    pub token: Option<String>,
}

/// The results of the portal's answers that matter here.
#[derive(Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
struct Answer {
    session_handle: Option<String>,
    streams: Option<Vec<(u32, StreamInfo)>>,
    restore_token: Option<String>,
}

#[derive(Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
struct StreamInfo {
    position: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
    source_type: Option<u32>,
}

/// Whether the desktop can share a monitor. Asks the user nothing.
pub async fn offered() -> bool {
    let ask = async {
        let conn = Connection::session().await?;
        offers(&conn).await
    };
    matches!(tokio::time::timeout(Duration::from_secs(5), ask).await, Ok(Ok(true)))
}

async fn offers(conn: &Connection) -> zbus::Result<bool> {
    let types: u32 = proxy(conn, DEST, PATH, SCREEN_CAST).await?.get_property("AvailableSourceTypes").await?;
    Ok(types & MONITOR != 0)
}

/// One sharing session: ask, then keep it until the pictures are no longer needed, then close it.
pub struct ScreenCast {
    conn: Connection,
    /// Both listen from the start, so no answer is ever too fast.
    responses: MessageStream,
    closed: MessageStream,
    /// This connection's name as the portal writes it into paths.
    sender: String,
    count: u32,
    session: Option<OwnedObjectPath>,
    /// The question that is open.
    request: Option<OwnedObjectPath>,
}

impl ScreenCast {
    /// `app_id` lets the desktop name Conduit in its question.
    pub async fn connect(app_id: Option<&str>) -> Result<Self, CastError> {
        // Without a limit a portal that hangs would hold the view up for good.
        let conn = zbus::connection::Builder::session()?.method_timeout(PORTAL_WAIT).build().await?;
        Self::on(conn, app_id).await
    }

    async fn on(conn: Connection, app_id: Option<&str>) -> Result<Self, CastError> {
        if let Some(id) = app_id {
            // Older portals have no registry and find the name in their own way.
            let options: HashMap<&str, Value<'_>> = HashMap::new();
            let registry = proxy(&conn, DEST, PATH, REGISTRY).await?;
            if registry.call_method("Register", &(id, options)).await.is_err() {
                log::debug!("screen sharing: the app id is not registered with the portal");
            }
        }
        let rule = |interface: &'static str, member: &'static str| -> zbus::Result<MatchRule<'static>> {
            Ok(MatchRule::builder().msg_type(MessageType::Signal).sender(DEST)?.interface(interface)?.member(member)?.build())
        };
        let responses = MessageStream::for_match_rule(rule(REQUEST, "Response")?, &conn, None).await?;
        let closed = MessageStream::for_match_rule(rule(SESSION, "Closed")?, &conn, None).await?;
        let sender = match conn.unique_name() {
            Some(n) => n.as_str().trim_start_matches(':').replace('.', "_"),
            None => "0".to_owned(),
        };
        Ok(ScreenCast { conn, responses, closed, sender, count: 0, session: None, request: None })
    }

    /// Opens a session for one monitor. The desktop asks the user, unless `token` still counts.
    /// When this is given up half-way, [`close`](Self::close) takes the question back.
    pub async fn ask(&mut self, token: Option<&str>) -> Result<Cast, CastError> {
        let conn = self.conn.clone();
        let portal = proxy(&conn, DEST, PATH, SCREEN_CAST).await?;
        let version: u32 = portal.get_property("version").await.map_err(|_| CastError::Missing)?;

        let session_name = self.name("session");
        let session = OwnedObjectPath::try_from(format!("{PATH}/session/{}/{session_name}", self.sender))?;
        self.session = Some(session.clone());
        let mut options = self.options();
        options.insert("session_handle_token", Value::from(session_name));
        let made = self.request(&portal, "CreateSession", &(options,), PORTAL_WAIT).await?;
        let session = match made.session_handle.map(OwnedObjectPath::try_from) {
            Some(Ok(path)) => path,
            _ => session,
        };
        self.session = Some(session.clone());

        let mut options = self.options();
        options.insert("types", Value::from(MONITOR));
        options.insert("multiple", Value::from(false));
        let cursors: u32 = if version >= 2 { portal.get_property("AvailableCursorModes").await.unwrap_or(0) } else { 0 };
        if cursors & CURSOR_IN_PICTURE != 0 {
            options.insert("cursor_mode", Value::from(CURSOR_IN_PICTURE));
        }
        if version >= 4 {
            options.insert("persist_mode", Value::from(PERSIST));
            if let Some(t) = token {
                options.insert("restore_token", Value::from(t.to_owned()));
            }
        }
        let path: &ObjectPath<'_> = &session;
        self.request(&portal, "SelectSources", &(path, options), PORTAL_WAIT).await?;

        let options = self.options();
        let started = self.request(&portal, "Start", &(path, "", options), USER_WAIT).await?;
        let (node, info) = started.streams.unwrap_or_default().into_iter().next().ok_or(CastError::Nothing)?;

        let none: HashMap<&str, Value<'_>> = HashMap::new();
        let remote = portal.call_method("OpenPipeWireRemote", &(path, none)).await?;
        let fd: zvariant::OwnedFd = remote.body().deserialize()?;
        Ok(Cast {
            node,
            fd: fd.into(),
            place: StreamPlace {
                position: info.position,
                size: info.size,
                monitor: info.source_type.is_none_or(|t| t == MONITOR),
            },
            token: started.restore_token.filter(|t| !t.is_empty()),
        })
    }

    /// Returns when the desktop ends the session, for example with its own "stop sharing" button.
    pub async fn ended(&mut self) {
        while let Some(msg) = self.closed.next().await {
            if msg.is_ok_and(|m| is_from(&m, self.session.as_ref())) {
                return;
            }
        }
    }

    /// Takes an open question off the screen and ends the session.
    pub async fn close(mut self) {
        for (path, interface) in [(self.request.take(), REQUEST), (self.session.take(), SESSION)] {
            let Some(path) = path else { continue };
            let call = async { proxy(&self.conn, DEST, path.into_inner(), interface).await?.call_method("Close", &()).await };
            // It may be gone already, which is as good.
            let _ = tokio::time::timeout(Duration::from_secs(2), call).await;
        }
        let _ = self.conn.close().await;
    }

    fn name(&mut self, kind: &str) -> String {
        self.count += 1;
        format!("conduit_{kind}_{}_{}", std::process::id(), self.count)
    }

    fn options(&mut self) -> HashMap<&'static str, Value<'static>> {
        HashMap::from([("handle_token", Value::from(self.name("ask")))])
    }

    /// Calls `method` and waits for the answer to the request it opens.
    async fn request<B>(&mut self, portal: &zbus::Proxy<'_>, method: &str, body: &B, wait: Duration) -> Result<Answer, CastError>
    where
        B: serde::Serialize + zvariant::DynamicType,
    {
        let reply = portal.call_method(method, body).await?;
        let handle: OwnedObjectPath = reply.body().deserialize()?;
        self.request = Some(handle.clone());
        let (responses, closed, session) = (&mut self.responses, &mut self.closed, self.session.as_ref());
        let answer = async {
            loop {
                tokio::select! {
                    biased;
                    msg = responses.next() => {
                        let msg = msg.ok_or(CastError::Closed)??;
                        if is_from(&msg, Some(&handle)) {
                            return Ok::<Message, CastError>(msg);
                        }
                    }
                    msg = closed.next() => {
                        if is_from(&msg.ok_or(CastError::Closed)??, session) {
                            return Err(CastError::Closed);
                        }
                    }
                }
            }
        };
        // Unanswered, the question stays noted, for `close`.
        let answer = tokio::time::timeout(wait, answer).await.map_err(|_| CastError::Timeout)?;
        self.request = None;
        let answer = answer?;
        let body = answer.body();
        let (code, results): (u32, Answer) = body.deserialize()?;
        match code {
            0 => Ok(results),
            1 => Err(CastError::Declined),
            other => Err(CastError::Refused(other)),
        }
    }
}

fn is_from(msg: &Message, path: Option<&OwnedObjectPath>) -> bool {
    path.is_some_and(|p| msg.header().path().is_some_and(|m| m.as_str() == p.as_str()))
}

// ---------------------------------------------------------------------------------------------
// Where a tap on the picture lands

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// One monitor in the desktop's coordinates. `scale`: pixels per unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub area: Area,
    pub scale: f64,
}

/// Which monitor a shared picture shows; `None` when that is not certain, and a tap could land on the
/// wrong one.
pub fn shown_monitor(place: &StreamPlace, monitors: &[Monitor]) -> Option<Area> {
    if !place.monitor {
        return None;
    }
    if let [only] = monitors {
        return Some(only.area);
    }
    let (w, h) = place.size?;
    // Some portals give the size in pixels.
    let near = |units: i32, scale: f64, got: i32| units == got || (f64::from(units) * scale - f64::from(got)).abs() < 2.0;
    let same: Vec<&Monitor> =
        monitors.iter().filter(|m| near(m.area.width, m.scale, w) && near(m.area.height, m.scale, h)).collect();
    match same[..] {
        [] => None,
        [one] => Some(one.area),
        // Two of a size: the position tells. Some portals say (0, 0) for each, so that one proves nothing.
        _ => {
            let at = place.position.filter(|p| *p != (0, 0))?;
            same.iter().find(|m| (m.area.x, m.area.y) == at).map(|m| m.area)
        }
    }
}

/// A point on the picture of `shown` (fractions, 0..=1) as fractions of the whole desktop.
pub fn on_desktop(x: f64, y: f64, shown: &Area, monitors: &[Monitor]) -> (f64, f64) {
    let edges = |low: fn(&Area) -> i32, length: fn(&Area) -> i32| {
        let areas = || monitors.iter().map(|m| &m.area).chain([shown]);
        let start = areas().map(low).min().unwrap_or(0);
        let end = areas().map(|a| low(a) + length(a)).max().unwrap_or(0);
        (f64::from(start), f64::from((end - start).max(1)))
    };
    let along = |f: f64, start: i32, length: i32, (first, whole): (f64, f64)| {
        // The far edge of this monitor is the first line of the next one.
        let inside = (f.clamp(0.0, 1.0) * f64::from(length)).min(f64::from(length - 1).max(0.0));
        ((f64::from(start) + inside - first) / whole).clamp(0.0, 1.0)
    };
    (
        along(x, shown.x, shown.width, edges(|a| a.x, |a| a.width)),
        along(y, shown.y, shown.height, edges(|a| a.y, |a| a.height)),
    )
}

#[cfg(test)]
#[path = "screencast_tests.rs"]
mod tests;
