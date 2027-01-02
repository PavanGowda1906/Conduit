//! A Remote PC session: what the phone may do on this PC, and until when. Not exposed to Dart.
//!
//! Nothing happens before the user said yes on this PC ([`allow`]), for one session. It ends with the phone leaving its
//! page or the connection, with a stop here, and when this PC is locked; then everything held down is let go.

use crate::api::types::{BridgeError, ErrorKind, TunnelState};
use crate::core::{self, runtime};
use conduit_ffi::remote_pc::{RemotePcButton, RemotePcHostStatus, RemotePcInput, RemotePcListener, RemotePcMedia, RemotePcMessage, RemotePcPress};
use conduit_host::remote_pc::{is_locked, Button, Eye, Hands, Input, MediaKey, Press};
use conduit_host::winmgmt::Monitor;
use conduit_host::{pcmode, winmgmt};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::task::AbortHandle;

/// Pointer, keyboard, any text, absolute pointer, screen, media keys, lock (`conduit_protocol::remote_pc::caps`).
const CAN: u16 = 1 | 2 | 4 | 8 | 16 | 32 | 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum News {
    /// The phone opened its page and waits for a yes here.
    Asks,
    /// It left again.
    AskOver,
    Live,
    Ended,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    edge: u16,
    fps: u8,
    quality: u8,
}

struct Session {
    monitor: Monitor,
    hands: Hands,
    watch: AbortHandle,
    pictures: Option<AbortHandle>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // `hands` lets go of what is held by itself.
        self.watch.abort();
        if let Some(p) = &self.pictures {
            p.abort();
        }
    }
}

type Tell = Arc<dyn Fn(News) + Send + Sync>;

#[derive(Default)]
struct State {
    /// The phone shows its Remote PC page.
    open: bool,
    /// What it asked to see; kept while it waits for the yes.
    view: Option<View>,
    session: Option<Session>,
    tell: Option<Tell>,
}

fn state() -> MutexGuard<'static, State> {
    static STATE: Mutex<State> = Mutex::new(State { open: false, view: None, session: None, tell: None });
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a message of the phone leads to. Apart from the input itself, so it can be tested.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Nothing,
    /// Tell the phone whether it may.
    Answer(Option<News>),
    /// Start, change or end the pictures.
    Look,
    End,
}

impl State {
    fn on(&mut self, m: RemotePcMessage) -> Next {
        match m {
            RemotePcMessage::Open => {
                let new = !std::mem::replace(&mut self.open, true);
                Next::Answer(Some(if self.session.is_some() { News::Live } else { News::Asks }).filter(|_| new))
            }
            RemotePcMessage::Close => {
                let was = std::mem::take(&mut self.open);
                self.view = None;
                if self.session.is_some() { Next::End } else if was { Next::Answer(Some(News::AskOver)) } else { Next::Nothing }
            }
            RemotePcMessage::ViewStart { max_edge, fps, quality } => {
                self.view = Some(View { edge: max_edge, fps, quality });
                if self.session.is_some() { Next::Look } else { Next::Nothing }
            }
            RemotePcMessage::ViewStop => {
                self.view = None;
                if self.session.is_some() { Next::Look } else { Next::Nothing }
            }
            RemotePcMessage::Input { events } => {
                if let Some(s) = self.session.as_mut().filter(|_| self.open) {
                    s.hands.apply(events.into_iter().map(input).collect());
                }
                Next::Nothing
            }
            RemotePcMessage::Missed => {
                if let Some(s) = &mut self.session {
                    s.hands.release();
                }
                Next::Nothing
            }
        }
    }

    fn say(&self, n: News) {
        if let Some(tell) = &self.tell {
            tell(n);
        }
    }
}

fn input(e: RemotePcInput) -> Input {
    let press = |p| match p {
        RemotePcPress::Up => Press::Up,
        RemotePcPress::Down => Press::Down,
        RemotePcPress::Tap => Press::Tap,
    };
    match e {
        RemotePcInput::Move { dx, dy } => Input::Move { dx, dy },
        RemotePcInput::MoveTo { x, y } => Input::MoveTo { x, y },
        RemotePcInput::Button { button, press: p } => Input::Button(
            match button {
                RemotePcButton::Left => Button::Left,
                RemotePcButton::Right => Button::Right,
                RemotePcButton::Middle => Button::Middle,
            },
            press(p),
        ),
        RemotePcInput::Scroll { dx, dy } => Input::Scroll { dx, dy },
        RemotePcInput::Key { code, press: p, mods } => Input::Key { code, press: press(p), mods },
        RemotePcInput::Text { text } => Input::Text(text),
        RemotePcInput::Media { action } => Input::Media(match action {
            RemotePcMedia::PlayPause => MediaKey::PlayPause,
            RemotePcMedia::Next => MediaKey::Next,
            RemotePcMedia::Previous => MediaKey::Previous,
            RemotePcMedia::VolumeUp => MediaKey::VolumeUp,
            RemotePcMedia::VolumeDown => MediaKey::VolumeDown,
            RemotePcMedia::Mute => MediaKey::Mute,
            RemotePcMedia::Stop => MediaKey::Stop,
        }),
        RemotePcInput::Lock => Input::Lock,
    }
}

struct Listener;

impl RemotePcListener for Listener {
    fn on_remote_pc(&self, message: RemotePcMessage) {
        let next = state().on(message);
        match next {
            Next::Nothing => {}
            Next::Answer(news) => {
                if let Some(n) = news {
                    state().say(n);
                }
                answer();
            }
            Next::Look => look(),
            Next::End => end(),
        }
    }
}

/// Follows the phone's page; `tell` hears about it. One per client.
pub(crate) fn listen(tell: impl Fn(News) + Send + Sync + 'static) -> Result<(), BridgeError> {
    let c = core::client()?;
    state().tell = Some(Arc::new(tell));
    let sub = c.subscribe_remote_pc_messages(Arc::new(Listener));
    core::lock()?.replace_sub("remote_pc", sub);
    Ok(())
}

fn answer() {
    let allowed = state().session.is_some();
    let (Ok(c), Ok(rt)) = (core::client(), runtime()) else { return };
    let detail = if allowed { "" } else { "Allow it on the computer: Conduit, Mirror, Remote PC." };
    let status = RemotePcHostStatus { enabled: allowed, controlling: allowed, caps: if allowed { CAN } else { 0 }, backend: "Windows".into(), detail: detail.into() };
    rt.spawn(async move { c.send_remote_pc_status(status).await });
}

/// The user said yes, here and now. Waits for the phone's page when it is not open yet.
pub(crate) fn allow(monitor: u32) -> Result<bool, BridgeError> {
    let monitor = pcmode::in_order(winmgmt::monitors())
        .into_iter()
        .nth(monitor as usize)
        .ok_or_else(|| BridgeError::new(ErrorKind::InvalidArgument, "no such monitor"))?;
    let c = core::client()?;
    if TunnelState::from(c.session().state) != TunnelState::Active {
        return Err(BridgeError::new(ErrorKind::NotConnected, "not connected"));
    }
    let watch = runtime()?.spawn(until_over()).abort_handle();
    let open = {
        let mut s = state();
        s.session = Some(Session { hands: Hands::new(monitor.clone()), monitor, watch, pictures: None });
        s.open
    };
    answer();
    look();
    Ok(open)
}

/// Ends a session that nobody ended: a locked PC, a phone that is gone.
async fn until_over() {
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let here = core::client().is_ok_and(|c| TunnelState::from(c.session().state) == TunnelState::Active);
        if !here || is_locked() {
            // Not from inside: ending aborts this task.
            if let Ok(rt) = runtime() {
                rt.spawn(async { end() });
            }
            return;
        }
    }
}

/// Ends it, or declines the phone's question.
pub(crate) fn end() {
    let was = {
        let mut s = state();
        s.view = s.view.filter(|_| s.open);
        s.session.take()
    };
    let ended = was.is_some();
    // Lets go of everything held down, before anybody is told.
    drop(was);
    if ended {
        state().say(News::Ended);
    }
    answer();
}

/// The client goes away: nothing to tell the phone any more.
pub(crate) fn forget() {
    let was = {
        let mut s = state();
        (s.open, s.view) = (false, None);
        s.session.take()
    };
    let ended = was.is_some();
    drop(was);
    if ended {
        state().say(News::Ended);
    }
}

fn look() {
    let mut s = state();
    let view = s.view;
    let Some(session) = &mut s.session else { return };
    if let Some(old) = session.pictures.take() {
        old.abort();
    }
    if let (Some(v), Ok(rt)) = (view, runtime()) {
        session.pictures = Some(rt.spawn(pictures(session.monitor.clone(), v)).abort_handle());
    }
}

/// One picture at a time: the next is taken when the phone has shown the last. An unchanged screen is not sent again.
async fn pictures(monitor: Monitor, v: View) {
    let pause = Duration::from_millis(1000 / u64::from(v.fps.clamp(1, 15)));
    let mut eye = Some(Eye::new(monitor));
    let (mut number, mut failures) = (0u32, 0);
    loop {
        let began = Instant::now();
        let Some(mut e) = eye.take() else { return };
        // The first one always, and after a failure the phone may not have the last.
        let anyway = number == 0 || failures > 0;
        let Ok((e, picture)) = tokio::task::spawn_blocking(move || {
            let p = e.look(v.edge.clamp(240, 2560), v.quality, anyway);
            (e, p)
        })
        .await
        else {
            return;
        };
        eye = Some(e);
        if let Some(p) = picture {
            number = number.wrapping_add(1);
            let Ok(c) = core::client() else { return };
            match c.send_remote_pc_frame(number, p.width, p.height, p.jpeg).await {
                Ok(true) => failures = 0,
                // The phone shows something else; it asks again when it wants more.
                Ok(false) => return,
                Err(_) => failures += 1,
            }
            if failures > 5 {
                return;
            }
        }
        tokio::time::sleep(pause.saturating_sub(began.elapsed()).max(Duration::from_millis(5))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor() -> Monitor {
        Monitor { x: 0, y: 0, width: 100, height: 100, work_x: 0, work_y: 0, work_width: 100, work_height: 100, scale: 1.0, primary: true }
    }

    #[tokio::test]
    async fn nothing_before_the_yes_and_nothing_after_the_end() {
        let mut s = State::default();
        let view = || RemotePcMessage::ViewStart { max_edge: 1600, fps: 4, quality: 60 };
        assert_eq!(s.on(RemotePcMessage::Open), Next::Answer(Some(News::Asks)));
        assert_eq!(s.on(RemotePcMessage::Open), Next::Answer(None), "asked once, answered each time");
        // Kept for later, not looked at.
        assert_eq!(s.on(view()), Next::Nothing);
        assert!(s.view.is_some());
        assert_eq!(s.on(RemotePcMessage::Input { events: vec![RemotePcInput::Lock] }), Next::Nothing, "this PC would be locked now");
        assert_eq!(s.on(RemotePcMessage::Close), Next::Answer(Some(News::AskOver)));
        assert!(s.view.is_none());

        let watch = tokio::spawn(std::future::pending::<()>());
        s.session = Some(Session { hands: Hands::new(monitor()), monitor: monitor(), watch: watch.abort_handle(), pictures: None });
        // Input needs the phone's page too.
        assert_eq!(s.on(RemotePcMessage::Input { events: vec![RemotePcInput::Lock] }), Next::Nothing);
        assert_eq!(s.on(RemotePcMessage::Open), Next::Answer(Some(News::Live)));
        assert_eq!((s.on(view()), s.on(RemotePcMessage::ViewStop)), (Next::Look, Next::Look));
        assert_eq!(s.on(RemotePcMessage::Close), Next::End);
        s.session = None;
        assert!(watch.await.is_err_and(|e| e.is_cancelled()), "its watch ends with it");
    }
}
