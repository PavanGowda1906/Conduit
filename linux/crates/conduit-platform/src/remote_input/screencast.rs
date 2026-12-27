//! The desktop's own screen sharing (`org.freedesktop.portal.ScreenCast`), for desktops where `grim`
//! can't take pictures: GNOME, KDE and others on Wayland.
//!
//! The desktop asks the user which monitor to share, in a window of its own; Conduit only waits for
//! the answer. With a yes comes a token that opens the same monitor again without a question. It is
//! good for one use, each answer brings the next one, and it is as good as the permission itself: it
//! is never logged and has no `Debug`.

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::Duration;

use zbus::Connection;
use zvariant::{ObjectPath, OwnedObjectPath, Value};

use super::portal::{keep, PortalError, Talk, DEST, PATH, PORTAL_WAIT, USER_WAIT};
use crate::dbus::proxy;

const SCREEN_CAST: &str = "org.freedesktop.portal.ScreenCast";

/// `AvailableSourceTypes` and `types`: a whole monitor.
const MONITOR: u32 = 1;
/// `AvailableCursorModes` and `cursor_mode`: the pointer is part of the picture.
const CURSOR_IN_PICTURE: u32 = 2;

/// Where the shared picture comes from. The numbers are the desktop's coordinates, not pixels, and
/// some portals leave them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamPlace {
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
    /// A monitor, not a window (some portals offer windows whatever they are asked for).
    pub monitor: bool,
}

#[derive(Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
pub(super) struct StreamInfo {
    position: Option<(i32, i32)>,
    size: Option<(i32, i32)>,
    source_type: Option<u32>,
}

/// A monitor the desktop shares, for as long as the session it belongs to lasts.
#[derive(Clone)]
pub struct SharedScreen {
    conn: Connection,
    session: OwnedObjectPath,
    /// The PipeWire node with the pictures.
    pub node: u32,
    pub place: StreamPlace,
}

impl SharedScreen {
    /// The first of `streams`, if the user shared any.
    pub(super) fn of(conn: &Connection, session: &OwnedObjectPath, streams: Option<Vec<(u32, StreamInfo)>>) -> Option<Self> {
        let (node, info) = streams.unwrap_or_default().into_iter().next()?;
        let monitor = info.source_type.is_none_or(|t| t == MONITOR);
        let place = StreamPlace { position: info.position, size: info.size, monitor };
        Some(SharedScreen { conn: conn.clone(), session: session.clone(), node, place })
    }

    /// A PipeWire connection that has the pictures. Asks nobody.
    pub async fn open(&self) -> Result<OwnedFd, PortalError> {
        let none: HashMap<&str, Value<'_>> = HashMap::new();
        let session: &ObjectPath<'_> = &self.session;
        let portal = proxy(&self.conn, DEST, PATH, SCREEN_CAST).await?;
        let remote = portal.call_method("OpenPipeWireRemote", &(session, none)).await?;
        let fd: zvariant::OwnedFd = remote.body().deserialize()?;
        Ok(fd.into())
    }
}

/// The user said yes. No `Debug`: see the module docs about the token.
pub struct Cast {
    pub screen: SharedScreen,
    /// Opens the same monitor next time. `None`: the desktop will ask again.
    pub token: Option<String>,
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

/// Makes one monitor part of `session`. `kept`: the token of the last yes. `None` when the yes is not
/// kept here: a remote control session keeps it for its devices and its screen together, and the
/// portal refuses to be asked twice.
pub(super) async fn select_monitor(talk: &mut Talk, session: &OwnedObjectPath, kept: Option<Option<&str>>) -> Result<(), PortalError> {
    let conn = talk.conn.clone();
    let portal = proxy(&conn, DEST, PATH, SCREEN_CAST).await?;
    let version: u32 = portal.get_property("version").await.map_err(|_| PortalError::Missing)?;
    let mut options = talk.options();
    options.insert("types", Value::from(MONITOR));
    options.insert("multiple", Value::from(false));
    let cursors: u32 = if version >= 2 { portal.get_property("AvailableCursorModes").await.unwrap_or(0) } else { 0 };
    if cursors & CURSOR_IN_PICTURE != 0 {
        options.insert("cursor_mode", Value::from(CURSOR_IN_PICTURE));
    }
    if let Some(token) = kept.filter(|_| version >= 4) {
        keep(&mut options, token);
    }
    let session: &ObjectPath<'_> = session;
    talk.request(&portal, "SelectSources", &(session, options), PORTAL_WAIT).await?;
    Ok(())
}

/// One sharing session: ask, then keep it until the pictures are no longer needed, then close it.
pub struct ScreenCast(Talk);

impl ScreenCast {
    /// `app_id` lets the desktop name Conduit in its question.
    pub async fn connect(app_id: Option<&str>) -> Result<Self, PortalError> {
        Ok(ScreenCast(Talk::connect(app_id).await?))
    }

    /// Opens a session for one monitor. The desktop asks the user, unless `token` still counts.
    /// When this is given up half-way, [`close`](Self::close) takes the question back.
    pub async fn ask(&mut self, token: Option<&str>) -> Result<Cast, PortalError> {
        let talk = &mut self.0;
        let conn = talk.conn.clone();
        let portal = proxy(&conn, DEST, PATH, SCREEN_CAST).await?;
        let _: u32 = portal.get_property("version").await.map_err(|_| PortalError::Missing)?;
        let session = talk.open_session(&portal).await?;
        select_monitor(talk, &session, Some(token)).await?;
        let options = talk.options();
        let path: &ObjectPath<'_> = &session;
        let started = talk.request(&portal, "Start", &(path, "", options), USER_WAIT).await?;
        let screen = SharedScreen::of(&conn, &session, started.streams).ok_or(PortalError::Nothing)?;
        Ok(Cast { screen, token: started.restore_token.filter(|t| !t.is_empty()) })
    }

    /// Returns when the desktop ends the session, for example with its own "stop sharing" button.
    pub async fn ended(&mut self) {
        self.0.ended().await;
    }

    /// Takes an open question off the screen and ends the session.
    pub async fn close(self) {
        self.0.close().await;
    }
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
