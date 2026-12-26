//! The phone sees this computer's screen: which way works here, what the user is told, and the
//! pictures of the two ways that need no `grim`.
//!
//! | Session | Way | Who is asked |
//! |---|---|---|
//! | Wayland, the compositor serves `grim` (wlroots, Hyprland) | `grim`, as before | nobody |
//! | Wayland, any other (GNOME, KDE) | the desktop's screen sharing (portal + PipeWire) | the user, by the desktop |
//! | X11 | `ximagesrc` | nobody: X11 has no such question |
//!
//! Where the phone also controls the computer through the desktop ([`super::control`]), the picture comes
//! out of that session, and the user answers one question for both.
//!
//! Before any of them stands the user's own switch, off by default. X11 is never tried inside a
//! Wayland session: there it shows only the windows of X11 apps, or nothing.
//!
//! The screen is open only while the phone looks at it. It is closed when the phone stops looking,
//! goes away or is stopped here, when the screen locks, and when the desktop ends the sharing. After
//! a no the phone has to open its page again before the desktop asks once more.
//!
//! Privacy: no picture is written anywhere, and neither pictures nor the desktop's token are logged.

use super::control::RESTORE_WAIT;
use crate::video::desktop_feed::{lacks, Feed, Lack, Source};
use conduit_ffi::remote_pc::FrameAck;
use conduit_platform::remote_input::screencast::{self, on_desktop, shown_monitor, Area, Monitor, ScreenCast, SharedScreen, StreamPlace};
use conduit_platform::remote_input::{self as ri, InputAction, PortalError};
use conduit_platform::screen_lock;
use conduit_protocol::remote_pc::{caps, RemotePcStatus, ScreenFrame};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// `Settings::extra` key: the desktop's token that opens the shared monitor without a question.
pub const KEY_SCREEN_TOKEN: &str = "remote_pc_screen_token";

type Extra = serde_json::Map<String, serde_json::Value>;

/// One of the desktop's tokens ([`KEY_SCREEN_TOKEN`], [`super::control::KEY_CONTROL_TOKEN`]).
pub fn token(extra: &Extra, key: &str) -> Option<String> {
    extra.get(key).and_then(serde_json::Value::as_str).filter(|t| !t.is_empty()).map(str::to_owned)
}

pub fn write_token(extra: &mut Extra, key: &str, token: Option<String>) {
    match token {
        Some(t) => extra.insert(key.to_owned(), serde_json::Value::String(t)),
        None => extra.remove(key),
    };
}

// ---------------------------------------------------------------------------------------------
// Which way works here

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Method {
    Grim(PathBuf),
    /// The desktop's screen sharing.
    Portal,
    X11,
}

impl Method {
    /// For the Settings row, after "Screen view:".
    pub fn name(&self) -> &'static str {
        match self {
            Method::Grim(_) => "grim",
            Method::Portal => "your desktop's screen sharing, which asks you first",
            Method::X11 => "X11",
        }
    }
}

/// Why the phone can't see the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    Grim,
    PipeWirePlugin,
    GoodPlugins,
    /// The desktop has no screen sharing.
    Portal,
    /// Built without GStreamer.
    Build,
    Session,
}

impl Missing {
    pub fn text(self) -> &'static str {
        match self {
            Missing::Grim => "Screen view needs grim (a Wayland screenshot tool).",
            Missing::PipeWirePlugin => {
                "Screen view needs GStreamer's PipeWire plugin: install gst-plugin-pipewire (Arch), pipewire-gstreamer \
                 (Fedora) or gstreamer1.0-pipewire (Debian, Ubuntu). Then restart Conduit."
            }
            Missing::GoodPlugins => {
                "Screen view needs the GStreamer base and good plugins: install gst-plugins-good (Arch), \
                 gstreamer1-plugins-good (Fedora) or gstreamer1.0-plugins-good (Debian, Ubuntu). Then restart Conduit."
            }
            Missing::Portal => "Screen view needs a desktop portal with screen sharing, and this desktop has none.",
            Missing::Build => "Screen view needs GStreamer on this desktop, and this build of Conduit has none.",
            Missing::Session => "Screen view needs a Wayland or X11 session.",
        }
    }

    /// For the phone when the whole text does not fit there.
    pub fn short(self) -> &'static str {
        match self {
            Missing::PipeWirePlugin | Missing::GoodPlugins => "Screen view needs a package: see Settings in Conduit on the computer.",
            other => other.text(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Session {
    Wayland,
    X11,
    None,
}

fn session(wayland_display: bool, x_display: bool, session_type: Option<&str>) -> Session {
    if wayland_display || session_type == Some("wayland") {
        Session::Wayland
    } else if x_display {
        Session::X11
    } else {
        Session::None
    }
}

/// What was found here.
struct Facts {
    session: Session,
    grim: Option<PathBuf>,
    /// The compositor serves `grim`; `None`: it could not be asked.
    grim_served: Option<bool>,
    portal: bool,
    /// What the pictures of the session's other way still need.
    lack: Option<Lack>,
}

fn choose(f: Facts) -> Result<Method, Missing> {
    let ready = |m: Method| match f.lack {
        None => Ok(m),
        Some(Lack::Build) => Err(Missing::Build),
        Some(Lack::Element("pipewiresrc")) => Err(Missing::PipeWirePlugin),
        Some(Lack::Element(_)) => Err(Missing::GoodPlugins),
    };
    match f.session {
        Session::None => Err(Missing::Session),
        Session::X11 => ready(Method::X11),
        Session::Wayland => match (f.grim, f.grim_served) {
            (Some(grim), Some(true) | None) => Ok(Method::Grim(grim)),
            // Where grim would work, that small tool is the better advice: it needs nothing else.
            (None, Some(true)) if !f.portal || f.lack.is_some() => Err(Missing::Grim),
            _ if f.portal => ready(Method::Portal),
            (None, None) => Err(Missing::Grim),
            _ => Err(Missing::Portal),
        },
    }
}

/// Finds the way that works here. Takes no picture and asks the user nothing. Blocks: not for the
/// main thread.
pub fn find_method(rt: &tokio::runtime::Handle) -> Result<Method, Missing> {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    let kind = std::env::var("XDG_SESSION_TYPE").ok();
    let session = session(set("WAYLAND_DISPLAY"), set("DISPLAY"), kind.as_deref());
    let wayland = session == Session::Wayland;
    let grim = ri::screen_capture_tool().filter(|_| wayland);
    let grim_served = if wayland { ri::grim_served() } else { None };
    if grim.is_some() && grim_served != Some(false) {
        return choose(Facts { session, grim, grim_served, portal: false, lack: None });
    }
    let portal = wayland && rt.block_on(screencast::offered());
    let lack = if session == Session::X11 || portal { lacks(wayland) } else { None };
    choose(Facts { session, grim, grim_served, portal, lack })
}

// ---------------------------------------------------------------------------------------------
// What the phone is told while and after it looks

/// Where a tap on the picture goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Taps {
    /// The picture is the whole desktop, or the desktop itself knows which part of it.
    Everywhere,
    /// The picture is one monitor of these.
    On(Area, Vec<Monitor>),
    /// Not known, so nowhere: it could hit something else.
    Nowhere,
}

impl Taps {
    pub fn of(place: Option<StreamPlace>, monitors: Vec<Monitor>) -> Taps {
        match place {
            None => Taps::Everywhere,
            Some(p) => match shown_monitor(&p, &monitors) {
                Some(area) => Taps::On(area, monitors),
                None => Taps::Nowhere,
            },
        }
    }

    /// Turns places on the picture into places on the desktop.
    pub fn apply(&self, actions: &mut Vec<InputAction>) {
        match self {
            Taps::Everywhere => {}
            Taps::On(area, monitors) => {
                for a in actions {
                    if let InputAction::MoveTo { x, y } = a {
                        (*x, *y) = on_desktop(*x, *y, area, monitors);
                    }
                }
            }
            // The click that follows was meant for that place, too.
            Taps::Nowhere => {
                if let Some(i) = actions.iter().position(|a| matches!(a, InputAction::MoveTo { .. })) {
                    actions.truncate(i);
                }
            }
        }
    }
}

/// Why the phone sees nothing any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The phone closed its view, or can't be reached.
    PhoneGone,
    /// The user said no to the desktop's question.
    Declined,
    /// Nobody answered it.
    Unanswered,
    /// "Stop sharing" in the desktop, or its session ended.
    Stopped,
    Locked,
    Failed,
}

impl End {
    fn text(self) -> Option<&'static str> {
        Some(match self {
            End::PhoneGone => return None,
            End::Declined => "Screen sharing was declined on the computer. Close and reopen Remote PC on the phone to be asked again.",
            End::Unanswered => "Nobody answered the question on the computer. Close and reopen Remote PC on the phone to be asked again.",
            End::Stopped => "Screen sharing was stopped on the computer. Close and reopen Remote PC on the phone to start it again.",
            End::Locked => "The computer is locked. Unlock it, then close and reopen Remote PC on the phone to see its screen.",
            End::Failed => "The computer's screen could not be shown. Close and reopen Remote PC on the phone to try again.",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum State {
    #[default]
    Idle,
    /// The desktop's question is on this computer's screen.
    Asking,
    Shown(Taps),
    /// Stays until the phone opens its page again.
    Ended(End),
}

impl State {
    /// What the phone may do now, and what it is told. The phone leaves its screen view, and shows
    /// `detail` in its place, when the computer no longer offers one.
    pub fn adjust(&self, s: &mut RemotePcStatus) {
        if !s.enabled {
            return;
        }
        let first = match self {
            State::Idle => return,
            State::Shown(taps) => {
                if *taps == Taps::Nowhere {
                    s.caps &= !caps::ABSOLUTE_POINTER;
                }
                return;
            }
            State::Asking => "The computer asks whether to share its screen. Answer there.",
            State::Ended(end) => {
                let Some(text) = end.text() else { return };
                s.caps &= !(caps::SCREEN_VIEW | caps::ABSOLUTE_POINTER);
                text
            }
        };
        s.detail = if s.detail.is_empty() { first.to_owned() } else { format!("{first} {}", s.detail) };
    }
}

// ---------------------------------------------------------------------------------------------
// The pictures

/// What the phone asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub max_edge: u16,
    pub fps: u8,
    pub quality: u8,
}

/// A view tells its owner. No `Debug`: the token.
pub enum Event {
    Asking,
    /// Keep this token (`None`: forget the old one).
    Token(Option<String>),
    /// Pictures follow. `None`: a tap on them needs no other place ([`Taps::Everywhere`]).
    Shown(Option<StreamPlace>),
    /// Nothing runs any more. Not sent when the owner stopped it.
    Ended(End),
}

/// A running view. Dropping it stops everything, also the desktop's question.
pub struct Running(watch::Sender<Request>);

impl Running {
    /// The phone asked again (another size, or a new connection): the same view goes on, so nobody is
    /// asked twice. False when it has ended.
    pub fn update(&self, r: Request) -> bool {
        self.0.send(r).is_ok()
    }
}

/// Where the pictures come from.
pub enum Job {
    X11,
    /// The desktop's screen sharing, which asks the user unless `token` still counts.
    Portal { app_id: Option<String>, token: Option<String> },
    /// The desktop's remote control already has the user's yes for this one.
    Control(SharedScreen),
}

/// The token to keep after the desktop answered. Each is good for one use.
pub(super) fn token_after(old: Option<&str>, answer: Result<Option<&str>, &PortalError>) -> Option<String> {
    let keep = match answer {
        Ok(new) => new,
        // Asked although there was one, so it no longer counts; and a no is a no.
        Err(PortalError::Declined | PortalError::Closed | PortalError::Timeout) => None,
        Err(_) => old,
    };
    keep.map(str::to_owned)
}

pub(super) fn end_of(e: &PortalError) -> End {
    match e {
        PortalError::Declined => End::Declined,
        PortalError::Closed => End::Stopped,
        PortalError::Timeout => End::Unanswered,
        PortalError::Missing | PortalError::Refused(_) | PortalError::Nothing | PortalError::Bus(_) => End::Failed,
    }
}

/// Waits for the desktop's answer. With a token there is no question; without one the user has to look
/// at this screen, which `notice` tells.
pub(super) async fn asking<A>(answer: impl Future<Output = A>, notice: impl FnOnce()) -> A {
    let mut answer = std::pin::pin!(answer);
    tokio::select! {
        biased;
        a = &mut answer => a,
        () = tokio::time::sleep(Duration::from_millis(700)) => {
            notice();
            answer.await
        }
    }
}

/// Whether the desktop ended a session because it locks, which takes nothing back. Some end it a moment
/// before they say that they are locked.
pub(super) async fn by_lock() -> bool {
    for wait in [0, 300, 700] {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if screen_lock::locked_now().await {
            return true;
        }
    }
    false
}

/// Starts a view on `rt`. `send` delivers one picture and says what the phone did with it.
pub fn start<S, F, T>(rt: &tokio::runtime::Handle, job: Job, first: Request, send: S, tell: T) -> Running
where
    S: Fn(ScreenFrame) -> F + Send + Sync + 'static,
    F: Future<Output = Option<FrameAck>> + Send,
    T: Fn(Event) + Send + Sync + 'static,
{
    let (tx, request) = watch::channel(first);
    rt.spawn(async move {
        let mut open = Open::default();
        let mut locks = screen_lock::watch();
        let mut stop = request.clone();
        let (restoring, mut restored) = watch::channel(false);
        let end = {
            let mut share = std::pin::pin!(share(&mut open, job, &request, &restoring, &send, &tell));
            let end = tokio::select! {
                biased;
                () = stopped(&mut stop) => None,
                Some(()) = locks.recv() => Some(End::Locked),
                end = &mut share => Some(end),
            };
            if *restored.borrow_and_update() {
                until_restored(share, &mut restored, RESTORE_WAIT).await;
            }
            end
        };
        open.close().await;
        if let Some(end) = end {
            log::info!("remote pc: screen view ended ({end:?})");
            tell(Event::Ended(end));
        }
    });
    Running(tx)
}

/// A kept yes is good for one use, and the desktop's answer brings the next one: `work`, which nobody
/// waits for any more, goes on until that is there, but no longer than `patience`.
async fn until_restored(work: impl Future, restored: &mut watch::Receiver<bool>, patience: Duration) {
    let _ = tokio::time::timeout(patience, async {
        tokio::select! {
            _ = work => {}
            _ = restored.wait_for(|restoring| !restoring) => {}
        }
    })
    .await;
}

/// The owner dropped its [`Running`].
async fn stopped(request: &mut watch::Receiver<Request>) {
    while request.changed().await.is_ok() {}
}

/// What has to be closed, whatever happens.
#[derive(Default)]
struct Open {
    feed: Option<Arc<Feed>>,
    cast: Option<ScreenCast>,
}

impl Open {
    async fn close(&mut self) {
        if let Some(feed) = self.feed.take() {
            // Stopping GStreamer blocks for a moment.
            let _ = tokio::task::spawn_blocking(move || drop(feed)).await;
        }
        if let Some(cast) = self.cast.take() {
            cast.close().await;
        }
    }
}

async fn share<S, F, T>(open: &mut Open, mut job: Job, request: &watch::Receiver<Request>, restoring: &watch::Sender<bool>, send: &S, tell: &T) -> End
where
    S: Fn(ScreenFrame) -> F,
    F: Future<Output = Option<FrameAck>>,
    T: Fn(Event),
{
    if screen_lock::locked_now().await {
        return End::Locked;
    }
    let (mut seq, mut failures) = (0, 0);
    loop {
        let end = once(open, &mut job, request, &mut seq, restoring, send, tell).await;
        open.close().await;
        // Another resolution or a closed lid can end a source: start again a few times, as the Mac
        // does, but never with a new question.
        if end != End::Failed || failures >= 3 || matches!(job, Job::Portal { token: None, .. }) {
            return end;
        }
        failures += 1;
        log::info!("remote pc: screen view stopped, starting it again");
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn once<S, F, T>(
    open: &mut Open,
    job: &mut Job,
    request: &watch::Receiver<Request>,
    seq: &mut u32,
    restoring: &watch::Sender<bool>,
    send: &S,
    tell: &T,
) -> End
where
    S: Fn(ScreenFrame) -> F,
    F: Future<Output = Option<FrameAck>>,
    T: Fn(Event),
{
    let screen = match job {
        Job::X11 => None,
        Job::Control(screen) => {
            tell(Event::Shown(None));
            Some(screen.clone())
        }
        Job::Portal { app_id, token } => {
            let cast = match ScreenCast::connect(app_id.as_deref()).await {
                Ok(c) => open.cast.insert(c),
                Err(e) => return end_of(&e),
            };
            restoring.send_replace(token.is_some());
            let answer = asking(cast.ask(token.as_deref()), || tell(Event::Asking)).await;
            let keep = token_after(token.as_deref(), answer.as_ref().map(|c| c.token.as_deref()));
            if keep != *token {
                token.clone_from(&keep);
                tell(Event::Token(keep));
            }
            restoring.send_replace(false);
            match answer {
                Ok(c) => {
                    tell(Event::Shown(Some(c.screen.place)));
                    Some(c.screen)
                }
                Err(e) => {
                    log::info!("remote pc: the desktop does not share the screen: {e}");
                    return end_of(&e);
                }
            }
        }
    };
    let source = match screen {
        Some(screen) => match screen.open().await {
            Ok(fd) => Source::PipeWire { fd, node: screen.node },
            Err(e) => {
                log::warn!("remote pc: no screen view: {e}");
                return end_of(&e);
            }
        },
        None => {
            tell(Event::Shown(None));
            Source::X11 { fps: request.borrow().fps }
        }
    };
    let Open { feed, cast } = open;
    let look = async {
        let feed = match tokio::task::spawn_blocking(move || Feed::start(source)).await {
            Ok(Ok(f)) => feed.insert(Arc::new(f)),
            Ok(Err(problem)) => {
                log::warn!("remote pc: no screen view: {problem}");
                return End::Failed;
            }
            Err(_) => return End::Failed,
        };
        pictures(feed, request, seq, send).await
    };
    let end = tokio::select! {
        biased;
        () = ended(cast.as_mut()) => End::Stopped,
        end = look => settle(end, ended(cast.as_mut())).await,
    };
    if end == End::Stopped {
        if by_lock().await {
            return End::Locked;
        }
        if let Job::Portal { token, .. } = job {
            *token = None;
        }
        tell(Event::Token(None));
    }
    end
}

/// "Stop sharing" ends the pictures as well, and may be heard of a moment later. It must not pass for
/// a failure, which starts the view again.
async fn settle(end: End, ended: impl Future<Output = ()>) -> End {
    if end == End::Failed && tokio::time::timeout(Duration::from_secs(1), ended).await.is_ok() {
        return End::Stopped;
    }
    end
}

async fn ended(cast: Option<&mut ScreenCast>) {
    match cast {
        Some(c) => c.ended().await,
        None => std::future::pending().await,
    }
}

/// Sends the newest picture, waits until the phone took it, and so on, at most `fps` a second. A
/// desktop sends pictures only when something changed, so the last one is kept: it goes out again when
/// it did not arrive, and when the phone asks anew.
async fn pictures<S, F>(feed: &Arc<Feed>, request: &watch::Receiver<Request>, seq: &mut u32, send: &S) -> End
where
    S: Fn(ScreenFrame) -> F,
    F: Future<Output = Option<FrameAck>>,
{
    /// A source that is open shows something at once.
    const FIRST: Duration = Duration::from_secs(10);
    let mut asked = request.clone();
    let mut last: Option<ScreenFrame> = None;
    let mut errors = 0u32;
    loop {
        let started = tokio::time::Instant::now();
        let more = match last {
            None => tokio::time::timeout(FIRST, feed.changed()).await.unwrap_or(false),
            Some(_) if errors > 0 => true,
            Some(_) => tokio::select! {
                more = feed.changed() => more,
                Ok(()) = asked.changed() => true,
            },
        };
        if !more {
            return End::Failed;
        }
        let r = *request.borrow();
        let source = Arc::clone(feed);
        match tokio::task::spawn_blocking(move || source.take(u32::from(r.max_edge), r.quality)).await {
            Ok(Some(Ok(p))) => last = Some(ScreenFrame { seq: 0, width: p.width, height: p.height, jpeg: p.jpeg }),
            Ok(None) => {}
            Ok(Some(Err(_))) | Err(_) => return End::Failed,
        }
        if let Some(frame) = &mut last {
            *seq = seq.wrapping_add(1);
            // The phone draws only a number it has not seen.
            frame.seq = *seq;
            match send(frame.clone()).await {
                Some(FrameAck::Shown) => errors = 0,
                Some(FrameAck::Gone) => return End::PhoneGone,
                None => {
                    errors += 1;
                    if errors >= 5 {
                        return End::PhoneGone;
                    }
                }
            }
        }
        tokio::time::sleep_until(started + Duration::from_millis(1000 / u64::from(r.fps.max(1)))).await;
    }
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
