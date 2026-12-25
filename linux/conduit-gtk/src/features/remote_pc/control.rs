//! The phone controls this computer through the desktop's own remote control, where Conduit has no
//! pointer and keyboard of its own (GNOME and KDE without `/dev/uinput`).
//!
//! The desktop asks the user, once for the pointer, the keyboard and the screen. It does so when the
//! user turns the switch on in Settings: that is when somebody sits here to answer. Its yes is kept,
//! so nothing is asked when the phone begins. Where the desktop keeps no yes, or the user did not let
//! it, the question comes when the phone begins.
//!
//! The session lasts only while the phone controls the computer: for that long the desktop shows that
//! its screen is shared. The phone's view of the screen comes out of the same session
//! ([`super::view::Job::Control`]).
//!
//! After a no, or an end by the desktop, only the phone opening its page again (or the switch) starts
//! another. Neither input nor the token is logged.

use super::view::{asking, by_lock, end_of, token_after, End};
use conduit_platform::remote_input::remote_desktop::{RemoteDesktop, Served};
use conduit_platform::remote_input::screencast::SharedScreen;
use conduit_platform::remote_input::{InputAction, InputCaps};
use conduit_platform::screen_lock;
use conduit_protocol::remote_pc::{caps, RemotePcStatus};
use std::future::Future;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// `Settings::extra` key: the desktop's token that brings its yes back without a question.
pub const KEY_CONTROL_TOKEN: &str = "remote_pc_control_token";

/// How long a desktop may take to bring a kept yes back after nobody needs it any more.
pub(super) const RESTORE_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum State {
    #[default]
    Idle,
    /// The desktop's question is on this computer's screen.
    Asking,
    /// What the user allowed. `screen`: the monitor, too.
    Allowed { caps: InputCaps, screen: bool },
    /// Stays until the phone opens its page again.
    Ended(End),
}

impl State {
    /// What the phone may do now, and what it is told. `screen`: its view of the screen depends on
    /// this session.
    pub fn adjust(self, s: &mut RemotePcStatus, screen: bool) {
        const POINTER: u16 = caps::POINTER | caps::ABSOLUTE_POINTER;
        const KEYBOARD: u16 = caps::KEYBOARD | caps::UNICODE_TEXT;
        const SCREEN: u16 = caps::SCREEN_VIEW | caps::ABSOLUTE_POINTER;
        if !s.enabled {
            return;
        }
        let first = match self {
            State::Idle => return,
            State::Asking => "The computer asks whether to let this phone control it. Answer there.".to_owned(),
            State::Allowed { caps: got, screen: shown } => {
                let mut refused = Vec::new();
                for (gone, bits, name) in [
                    (!got.pointer, POINTER, "the pointer"),
                    (!got.keyboard, KEYBOARD, "the keyboard"),
                    (screen && !shown, SCREEN, "the screen"),
                ] {
                    if gone && s.caps & bits != 0 {
                        refused.push(name);
                    }
                    if gone {
                        s.caps &= !bits;
                    }
                }
                if !got.absolute {
                    s.caps &= !caps::ABSOLUTE_POINTER;
                }
                if refused.is_empty() {
                    return;
                }
                let what = refused.join(" and ");
                format!("The computer did not allow {what}. To be asked again, turn remote control off and on in its Conduit Settings.")
            }
            State::Ended(end) => {
                let Some(text) = why(end) else { return };
                s.caps &= !(POINTER | KEYBOARD);
                if screen {
                    s.caps &= !SCREEN;
                }
                text.to_owned()
            }
        };
        s.detail = if s.detail.is_empty() { first } else { format!("{first} {}", s.detail) };
    }

    /// For the Settings row, in place of how it works when it works.
    pub fn settings_text(self) -> Option<&'static str> {
        match self {
            State::Asking => Some("Your desktop asks whether Conduit may control this computer. Answer it to let the phone in."),
            State::Ended(End::Declined) => {
                Some("Your desktop did not allow it. It asks again when the phone opens Remote PC, or when you turn this off and on.")
            }
            State::Ended(End::Unanswered) => {
                Some("Your desktop's question was not answered. It asks again when the phone opens Remote PC, or when you turn this off and on.")
            }
            _ => None,
        }
    }
}

fn why(end: End) -> Option<&'static str> {
    Some(match end {
        End::PhoneGone => return None,
        End::Declined => "Remote control was declined on the computer. Close and reopen Remote PC on the phone to be asked again.",
        End::Unanswered => "Nobody answered the question on the computer. Close and reopen Remote PC on the phone to be asked again.",
        End::Stopped => "Remote control was stopped on the computer. Close and reopen Remote PC on the phone to start it again.",
        End::Locked => "The computer is locked. Unlock it, then close and reopen Remote PC on the phone.",
        End::Failed => "The computer's desktop could not be controlled. Close and reopen Remote PC on the phone to try again.",
    })
}

/// A session tells its owner. No `Debug`: the token.
pub enum Event {
    Asking,
    /// Keep this token (`None`: forget the old one).
    Token(Option<String>),
    Allowed(InputCaps, Option<SharedScreen>),
    /// Nothing runs any more. Not sent when the owner stopped it.
    Ended(End),
}

pub type Input = mpsc::UnboundedSender<Vec<InputAction>>;

/// A running session. Dropping it lets go of everything held down and ends it, also the desktop's
/// question.
pub struct Running {
    input: Input,
    stop: oneshot::Sender<()>,
    /// Its other end is gone once nothing is held down any more.
    released: std::sync::mpsc::Receiver<()>,
}

impl Running {
    /// Where the phone's input goes. What arrives before the user's yes is dropped.
    pub fn input(&self) -> Input {
        self.input.clone()
    }

    /// The app ends: a key that is still down would stay down. Waits for a moment at most.
    pub fn stop_and_wait(self) {
        drop(self.stop);
        let _ = self.released.recv_timeout(Duration::from_millis(500));
    }
}

pub struct Job {
    pub app_id: Option<String>,
    pub token: Option<String>,
    /// The phone's view of the screen needs the desktop's yes as well.
    pub screen: bool,
}

pub fn start<T>(rt: &tokio::runtime::Handle, job: Job, tell: T) -> Running
where
    T: Fn(Event) + Send + Sync + 'static,
{
    let (input, mut phone) = mpsc::unbounded_channel();
    let (stop, mut stopped) = oneshot::channel();
    let (holds, released) = std::sync::mpsc::channel::<()>();
    rt.spawn(async move {
        let mut desk = None;
        let mut locks = screen_lock::watch();
        let patience = job.token.as_ref().map(|_| RESTORE_WAIT);
        let answer = answered(ask(&mut desk, &job, &tell), &mut stopped, patience).await;
        let end = match (answer, desk.as_mut()) {
            (Some(Ok(())), Some(d)) => match d.serve(&mut phone, &mut stopped, &mut locks).await {
                Served::Stopped => None,
                Served::Failed => Some(End::Failed),
                Served::Closed if by_lock().await => Some(End::Locked),
                Served::Closed => {
                    tell(Event::Token(None));
                    Some(End::Stopped)
                }
            },
            (Some(Err(end)), _) => Some(end),
            _ => None,
        };
        drop(holds);
        if let Some(d) = desk.take() {
            d.close().await;
        }
        if let Some(end) = end {
            log::info!("remote pc: the desktop's remote control ended ({end:?})");
            tell(Event::Ended(end));
        }
    });
    Running { input, stop, released }
}

/// The desktop's answer, or `None` when the owner stops it first. A kept yes is good for one use, and the
/// answer brings the next one: `patience` is how long that answer is still waited for then.
async fn answered<A>(ask: impl Future<Output = A>, stopped: &mut oneshot::Receiver<()>, patience: Option<Duration>) -> Option<A> {
    let mut ask = std::pin::pin!(ask);
    tokio::select! {
        biased;
        _ = stopped => {
            if let Some(patience) = patience {
                let _ = tokio::time::timeout(patience, ask).await;
            }
            None
        }
        a = &mut ask => Some(a),
    }
}

async fn ask<T: Fn(Event)>(desk: &mut Option<RemoteDesktop>, job: &Job, tell: &T) -> Result<(), End> {
    if screen_lock::locked_now().await {
        return Err(End::Locked);
    }
    let d = desk.insert(RemoteDesktop::connect(job.app_id.as_deref()).await.map_err(|e| end_of(&e))?);
    let answer = asking(d.ask(job.screen, job.token.as_deref()), || tell(Event::Asking)).await;
    let keep = token_after(job.token.as_deref(), answer.as_ref().map(|g| g.token.as_deref()));
    if keep != job.token {
        tell(Event::Token(keep));
    }
    match answer {
        Ok(g) => {
            log::info!("remote pc: allowed: pointer {}, keyboard {}, screen {}", g.caps.pointer, g.caps.keyboard, g.screen.is_some());
            tell(Event::Allowed(g.caps, g.screen));
            Ok(())
        }
        Err(e) => {
            log::info!("remote pc: the desktop does not let the phone control it: {e}");
            Err(end_of(&e))
        }
    }
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
