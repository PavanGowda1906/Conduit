//! What the talks with the desktop's portal have in common ([`screencast`](super::screencast),
//! [`remote_desktop`](super::remote_desktop)): a session, and requests that the portal answers later,
//! most of them at once and one of them after it asked the user.
//!
//! Every [`Talk`] has a connection to the session bus of its own. The portal ends a session, and takes
//! its question off the screen, when the connection that asked goes away, so nothing is left behind
//! even when [`Talk::close`] was never reached.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::StreamExt;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, Message, MessageStream};
use zvariant::{OwnedObjectPath, Value};

use super::screencast::StreamInfo;
use crate::dbus::proxy;

pub(super) const DEST: &str = "org.freedesktop.portal.Desktop";
pub(super) const PATH: &str = "/org/freedesktop/portal/desktop";
pub(super) const REQUEST: &str = "org.freedesktop.portal.Request";
pub(super) const SESSION: &str = "org.freedesktop.portal.Session";
const REGISTRY: &str = "org.freedesktop.host.portal.Registry";

/// `persist_mode`: until the user takes the permission back.
const PERSIST: u32 = 2;

/// What the portal answers by itself.
pub(super) const PORTAL_WAIT: Duration = Duration::from_secs(20);
/// What it asks the user about.
pub(super) const USER_WAIT: Duration = Duration::from_secs(180);

pub(super) type Options = HashMap<&'static str, Value<'static>>;

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("the desktop's portal does not offer this")]
    Missing,
    #[error("the user said no")]
    Declined,
    #[error("the desktop ended the session")]
    Closed,
    #[error("nobody answered")]
    Timeout,
    #[error("the portal ended the request with code {0}")]
    Refused(u32),
    #[error("the user allowed nothing")]
    Nothing,
    #[error("D-Bus: {0}")]
    Bus(#[from] zbus::Error),
}

impl From<zvariant::Error> for PortalError {
    fn from(e: zvariant::Error) -> Self {
        PortalError::Bus(e.into())
    }
}

/// The results of the portal's answers that matter here.
#[derive(Default, zvariant::DeserializeDict, zvariant::Type)]
#[zvariant(signature = "dict")]
pub(super) struct Answer {
    session_handle: Option<String>,
    pub streams: Option<Vec<(u32, StreamInfo)>>,
    pub devices: Option<u32>,
    pub restore_token: Option<String>,
}

/// Asks the portal to keep the user's yes, and shows it the last one.
pub(super) fn keep(options: &mut Options, token: Option<&str>) {
    options.insert("persist_mode", Value::from(PERSIST));
    if let Some(t) = token {
        options.insert("restore_token", Value::from(t.to_owned()));
    }
}

/// One session: ask, then keep it for as long as it is needed, then close it.
pub(super) struct Talk {
    pub conn: Connection,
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

impl Talk {
    /// `app_id` lets the desktop name Conduit in its question.
    pub async fn connect(app_id: Option<&str>) -> Result<Self, PortalError> {
        // Without a limit a portal that hangs would hold everything up for good.
        let conn = zbus::connection::Builder::session()?.method_timeout(PORTAL_WAIT).build().await?;
        Self::on(conn, app_id).await
    }

    pub async fn on(conn: Connection, app_id: Option<&str>) -> Result<Self, PortalError> {
        if let Some(id) = app_id {
            // Older portals have no registry and find the name in their own way.
            let options: HashMap<&str, Value<'_>> = HashMap::new();
            let registry = proxy(&conn, DEST, PATH, REGISTRY).await?;
            if registry.call_method("Register", &(id, options)).await.is_err() {
                log::debug!("portal: the app id is not registered");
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
        Ok(Talk { conn, responses, closed, sender, count: 0, session: None, request: None })
    }

    /// `CreateSession` of `portal`.
    pub async fn open_session(&mut self, portal: &zbus::Proxy<'_>) -> Result<OwnedObjectPath, PortalError> {
        let name = self.name("session");
        let guess = OwnedObjectPath::try_from(format!("{PATH}/session/{}/{name}", self.sender))?;
        self.session = Some(guess.clone());
        let mut options = self.options();
        options.insert("session_handle_token", Value::from(name));
        let made = self.request(portal, "CreateSession", &(options,), PORTAL_WAIT).await?;
        let session = match made.session_handle.map(OwnedObjectPath::try_from) {
            Some(Ok(path)) => path,
            _ => guess,
        };
        self.session = Some(session.clone());
        Ok(session)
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

    pub fn options(&mut self) -> Options {
        HashMap::from([("handle_token", Value::from(self.name("ask")))])
    }

    /// Calls `method` and waits for the answer to the request it opens. When this is given up
    /// half-way, [`close`](Self::close) takes the question back.
    pub async fn request<B>(&mut self, portal: &zbus::Proxy<'_>, method: &str, body: &B, wait: Duration) -> Result<Answer, PortalError>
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
                        let msg = msg.ok_or(PortalError::Closed)??;
                        if is_from(&msg, Some(&handle)) {
                            return Ok::<Message, PortalError>(msg);
                        }
                    }
                    msg = closed.next() => {
                        if is_from(&msg.ok_or(PortalError::Closed)??, session) {
                            return Err(PortalError::Closed);
                        }
                    }
                }
            }
        };
        // Unanswered, the question stays noted, for `close`.
        let answer = tokio::time::timeout(wait, answer).await.map_err(|_| PortalError::Timeout)?;
        self.request = None;
        let answer = answer?;
        let body = answer.body();
        let (code, results): (u32, Answer) = body.deserialize()?;
        match code {
            0 => Ok(results),
            1 => Err(PortalError::Declined),
            other => Err(PortalError::Refused(other)),
        }
    }
}

fn is_from(msg: &Message, path: Option<&OwnedObjectPath>) -> bool {
    path.is_some_and(|p| msg.header().path().is_some_and(|m| m.as_str() == p.as_str()))
}
