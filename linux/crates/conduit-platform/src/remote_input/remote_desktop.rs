//! Control through the desktop itself (`org.freedesktop.portal.RemoteDesktop`), where Conduit may make
//! no pointer and keyboard of its own: GNOME and KDE without `/dev/uinput` or ydotool.
//!
//! The desktop asks the user, once for the pointer, the keyboard and the screen, and shows for as long
//! as the session lasts that this computer is controlled. So a session lasts only while a phone
//! controls it. A yes is kept by the desktop; the token that brings it back is treated like the one of
//! [`screencast`](super::screencast).
//!
//! Every input waits for the portal's reply: the portal may handle calls side by side, and a key must
//! not come up before it went down. Meanwhile the pointer's motion adds up.
//!
//! Text is sent as characters, not as keys, so the keyboard layout here does not matter. What the
//! layout does not have at all, a desktop may leave out without telling.

use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use zbus::Connection;
use zvariant::{ObjectPath, OwnedObjectPath, Value};

use super::portal::{keep, PortalError, Talk, DEST, PATH, PORTAL_WAIT, USER_WAIT};
use super::screencast::{select_monitor, SharedScreen};
use super::{mod_keys, Held, InjectError, InputAction, InputCaps, InputReport, Press, Pressed};
use crate::dbus::proxy;

const REMOTE_DESKTOP: &str = "org.freedesktop.portal.RemoteDesktop";

/// For the Settings row and the phone.
pub const NAME: &str = "your desktop's remote control";

/// `AvailableDeviceTypes`, `types` and `devices`.
const KEYBOARD: u32 = 1;
const POINTER: u32 = 2;

/// How long one input may take.
const INPUT_WAIT: Duration = Duration::from_secs(2);

/// What the desktop can let Conduit control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub pointer: bool,
    pub keyboard: bool,
    /// It can keep the user's yes for the next time.
    pub remembers: bool,
}

impl Offer {
    /// What works after a yes. `screen`: the session shares the screen as well.
    pub fn report(self, screen: bool) -> InputReport {
        InputReport { backend: Some(NAME), caps: caps(self.pointer, self.keyboard, screen), detail: String::new() }
    }
}

fn caps(pointer: bool, keyboard: bool, picture: bool) -> InputCaps {
    InputCaps { pointer, keyboard, unicode_text: keyboard, absolute: pointer && picture }
}

/// Whether the desktop can be asked. Asks the user nothing.
pub async fn offered() -> Option<Offer> {
    let ask = async {
        let conn = Connection::session().await?;
        offers(&conn).await
    };
    tokio::time::timeout(Duration::from_secs(5), ask).await.ok()?.ok()?
}

async fn offers(conn: &Connection) -> zbus::Result<Option<Offer>> {
    let portal = proxy(conn, DEST, PATH, REMOTE_DESKTOP).await?;
    let types: u32 = portal.get_property("AvailableDeviceTypes").await?;
    let version: u32 = portal.get_property("version").await?;
    let offer = Offer { pointer: types & POINTER != 0, keyboard: types & KEYBOARD != 0, remembers: version >= 2 };
    Ok((offer.pointer || offer.keyboard).then_some(offer))
}

/// The user said yes, maybe not to everything. No `Debug`: the token.
pub struct Granted {
    pub caps: InputCaps,
    /// The monitor that belongs to the same yes.
    pub screen: Option<SharedScreen>,
    /// Brings the same yes back next time. `None`: the desktop will ask again.
    pub token: Option<String>,
}

/// Why [`RemoteDesktop::serve`] returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    /// Its owner stopped it.
    Stopped,
    /// The desktop ended the session.
    Closed,
    /// The desktop takes no input any more.
    Failed,
}

/// One session of control: ask, serve the phone, then close it.
pub struct RemoteDesktop {
    talk: Talk,
    hands: Hands,
}

impl RemoteDesktop {
    /// `app_id` lets the desktop name Conduit in its question.
    pub async fn connect(app_id: Option<&str>) -> Result<Self, PortalError> {
        Ok(Self::over(Talk::connect(app_id).await?))
    }

    fn over(talk: Talk) -> Self {
        let hands = Hands { conn: talk.conn.clone(), session: None, caps: InputCaps::default(), stream: None, held: Held::default() };
        RemoteDesktop { talk, hands }
    }

    /// Opens a session for the pointer and the keyboard, and with `screen` for one monitor. The desktop
    /// asks the user once about all of it, unless `token` still counts. When this is given up half-way,
    /// [`close`](Self::close) takes the question back.
    pub async fn ask(&mut self, screen: bool, token: Option<&str>) -> Result<Granted, PortalError> {
        let talk = &mut self.talk;
        let conn = talk.conn.clone();
        let portal = proxy(&conn, DEST, PATH, REMOTE_DESKTOP).await?;
        let version: u32 = portal.get_property("version").await.map_err(|_| PortalError::Missing)?;
        let types: u32 = portal.get_property("AvailableDeviceTypes").await.map_err(|_| PortalError::Missing)?;
        let session = talk.open_session(&portal).await?;
        let path: &ObjectPath<'_> = &session;

        let mut options = talk.options();
        options.insert("types", Value::from(types & (KEYBOARD | POINTER)));
        if version >= 2 {
            keep(&mut options, token);
        }
        talk.request(&portal, "SelectDevices", &(path, options), PORTAL_WAIT).await?;
        if screen {
            match select_monitor(talk, &session, None).await {
                Ok(()) => {}
                Err(e @ (PortalError::Closed | PortalError::Timeout)) => return Err(e),
                // The phone can still be a touchpad and a keyboard.
                Err(e) => log::info!("remote control: the screen can't be shared with it: {e}"),
            }
        }
        let options = talk.options();
        let started = talk.request(&portal, "Start", &(path, "", options), USER_WAIT).await?;
        let devices = started.devices.unwrap_or(0);
        let screen = SharedScreen::of(&conn, &session, started.streams);
        if devices & (KEYBOARD | POINTER) == 0 && screen.is_none() {
            return Err(PortalError::Nothing);
        }
        // Without its size nobody can say where on it a tap lands.
        let stream = screen.as_ref().and_then(|s| Some((s.node, s.place.size?)));
        let caps = caps(devices & POINTER != 0, devices & KEYBOARD != 0, stream.is_some());
        self.hands = Hands { conn, session: Some(session), caps, stream, held: Held::default() };
        Ok(Granted { caps, screen, token: started.restore_token.filter(|t| !t.is_empty()) })
    }

    /// Does what the phone says until `stop` (sent, or its sender dropped) or until the desktop ends the
    /// session. Lets go of everything the phone holds down when it stops, and when the screen locks. Neither
    /// waits for input that is still on its way: the rest of a long text is not typed any more.
    pub async fn serve(
        &mut self,
        phone: &mut mpsc::UnboundedReceiver<Vec<InputAction>>,
        stop: &mut oneshot::Receiver<()>,
        locks: &mut mpsc::UnboundedReceiver<()>,
    ) -> Served {
        let RemoteDesktop { talk, hands } = self;
        // Meant for before the yes: doing it now would be a surprise.
        while phone.try_recv().is_ok() {}
        let mut failures = 0;
        let served = loop {
            let mut actions = tokio::select! {
                biased;
                _ = &mut *stop => break Served::Stopped,
                () = talk.ended() => break Served::Closed,
                Some(()) = locks.recv() => {
                    hands.let_go().await;
                    continue;
                }
                actions = phone.recv() => match actions {
                    Some(a) => a,
                    None => break Served::Stopped,
                },
            };
            while let Ok(more) = phone.try_recv() {
                actions.extend(more);
            }
            let done = tokio::select! {
                biased;
                _ = &mut *stop => break Served::Stopped,
                () = talk.ended() => break Served::Closed,
                Some(()) = locks.recv() => {
                    // What waits behind it was meant for before the lock, too.
                    while phone.try_recv().is_ok() {}
                    hands.let_go().await;
                    continue;
                }
                done = hands.apply_all(merge_moves(actions)) => done,
            };
            match done {
                Ok(()) => failures = 0,
                Err(e) => {
                    failures += 1;
                    log::warn!("remote pc: input failed ({failures}): {e}");
                    hands.let_go().await;
                    if failures >= 3 {
                        break Served::Failed;
                    }
                }
            }
        };
        match served {
            // The session takes nothing any more, not even this.
            Served::Closed => drop(hands.held.take()),
            Served::Stopped | Served::Failed => hands.let_go().await,
        }
        served
    }

    /// Takes an open question off the screen and ends the session.
    pub async fn close(self) {
        self.talk.close().await;
    }
}

/// Motions in a row become one.
fn merge_moves(actions: Vec<InputAction>) -> Vec<InputAction> {
    let mut merged: Vec<InputAction> = Vec::with_capacity(actions.len());
    for a in actions {
        match (merged.last_mut(), &a) {
            (Some(InputAction::Move { dx: x, dy: y }), InputAction::Move { dx, dy }) => {
                *x += dx;
                *y += dy;
            }
            _ => merged.push(a),
        }
    }
    merged
}

/// The pointer and the keyboard of a session.
struct Hands {
    conn: Connection,
    session: Option<OwnedObjectPath>,
    caps: InputCaps,
    /// The shared picture: its number and its size in the desktop's units.
    stream: Option<(u32, (i32, i32))>,
    held: Held,
}

impl Hands {
    async fn apply_all(&mut self, actions: Vec<InputAction>) -> Result<(), InjectError> {
        // The pointer is not where the phone put it, and what follows was meant for that place.
        let mut astray = false;
        for a in &actions {
            if astray && !self.lets_go(a) {
                continue;
            }
            match self.apply(a).await {
                Ok(()) => {}
                Err(InjectError::Unsupported(_)) if matches!(a, InputAction::MoveTo { .. }) => astray = true,
                Err(InjectError::Unsupported(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// `action` releases something that is held down.
    fn lets_go(&self, action: &InputAction) -> bool {
        match action {
            InputAction::Button { button, press: Press::Up } => self.held.has(Pressed::Button(*button)),
            InputAction::Key { code, press: Press::Up, .. } => self.held.has(Pressed::Key(*code)),
            InputAction::LetGo => true,
            _ => false,
        }
    }

    async fn apply(&mut self, action: &InputAction) -> Result<(), InjectError> {
        match action {
            InputAction::LetGo => {}
            InputAction::Key { .. } | InputAction::Text(_) if !self.caps.keyboard => return Err(InjectError::Unsupported("the keyboard")),
            InputAction::Key { .. } | InputAction::Text(_) => {}
            _ if !self.caps.pointer => return Err(InjectError::Unsupported("the touchpad")),
            _ => {}
        }
        match action {
            InputAction::Move { dx, dy } => {
                let (session, none) = self.session()?;
                self.tell("NotifyPointerMotion", &(session, none, *dx, *dy)).await
            }
            InputAction::MoveTo { x, y } => {
                let (node, (w, h)) = self.stream.ok_or(InjectError::Unsupported("tap-to-click on the shared screen"))?;
                let along = |f: f64, length: i32| (f.clamp(0.0, 1.0) * f64::from(length)).min(f64::from(length - 1).max(0.0));
                let (session, none) = self.session()?;
                self.tell("NotifyPointerMotionAbsolute", &(session, none, node, along(*x, w), along(*y, h))).await
            }
            // 15 units a notch, as libinput has it and as the Wayland virtual pointer sends it.
            InputAction::Scroll { dx, dy } => {
                let (session, none) = self.session()?;
                self.tell("NotifyPointerAxis", &(session, none, dx * 15.0, dy * 15.0)).await
            }
            InputAction::Button { button, press } => self.press(Pressed::Button(*button), *press).await,
            InputAction::LetGo => {
                self.let_go().await;
                Ok(())
            }
            InputAction::Key { code, press: Press::Tap, mods } => {
                let around = mod_keys(mods & !self.held.mods());
                for k in &around {
                    self.set(Pressed::Key(*k), true).await?;
                }
                self.press(Pressed::Key(*code), Press::Tap).await?;
                for k in around.iter().rev() {
                    self.set(Pressed::Key(*k), false).await?;
                }
                Ok(())
            }
            InputAction::Key { code, press, .. } => self.press(Pressed::Key(*code), *press).await,
            InputAction::Text(text) => {
                for sym in text.chars().filter_map(keysym) {
                    self.press(Pressed::Symbol(sym), Press::Tap).await?;
                }
                Ok(())
            }
        }
    }

    async fn press(&mut self, what: Pressed, press: Press) -> Result<(), InjectError> {
        if press != Press::Up {
            self.set(what, true).await?;
        }
        if press != Press::Down {
            self.set(what, false).await?;
        }
        Ok(())
    }

    async fn set(&mut self, what: Pressed, down: bool) -> Result<(), InjectError> {
        if down {
            // Noted first: whether it arrived is not certain when this fails.
            self.held.set(what, true);
        }
        let (method, number) = match what {
            Pressed::Button(b) => ("NotifyPointerButton", i32::from(b.code())),
            Pressed::Key(code) => ("NotifyKeyboardKeycode", i32::from(code)),
            Pressed::Symbol(sym) => ("NotifyKeyboardKeysym", sym),
        };
        let (session, none) = self.session()?;
        self.tell(method, &(session, none, number, u32::from(down))).await?;
        if !down {
            self.held.set(what, false);
        }
        Ok(())
    }

    /// Releases everything that is held down. What the desktop does not take counts as held still, for the
    /// next time.
    async fn let_go(&mut self) {
        let mut stuck = Vec::new();
        for what in self.held.take() {
            if self.set(what, false).await.is_err() {
                stuck.push(what);
            }
        }
        for what in stuck.into_iter().rev() {
            self.held.set(what, true);
        }
    }

    /// How every input begins: the session, and no options.
    fn session(&self) -> Result<(&ObjectPath<'static>, HashMap<&'static str, Value<'static>>), InjectError> {
        let session = self.session.as_ref().ok_or(InjectError::Unsupported("control before the desktop's yes"))?;
        Ok((session, HashMap::new()))
    }

    /// One input. Neither what it was nor the portal's own words about it go into the error.
    async fn tell<B>(&self, method: &str, body: &B) -> Result<(), InjectError>
    where
        B: serde::Serialize + zvariant::DynamicType,
    {
        let call = self.conn.call_method(Some(DEST), PATH, Some(REMOTE_DESKTOP), method, body);
        match tokio::time::timeout(INPUT_WAIT, call).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err(InjectError::Protocol("the desktop's remote control refused an input".into())),
            Err(_) => Err(InjectError::Protocol("the desktop's remote control did not answer".into())),
        }
    }
}

/// The number X11 gave a character, which the portal takes. `None`: nothing a keyboard types.
fn keysym(c: char) -> Option<i32> {
    Some(match c {
        '\n' => 0xff0d,
        '\t' => 0xff09,
        c if c.is_control() => return None,
        ' '..='\u{ff}' => c as i32,
        c => 0x0100_0000 | c as i32,
    })
}

#[cfg(test)]
#[path = "remote_desktop_tests.rs"]
mod tests;
