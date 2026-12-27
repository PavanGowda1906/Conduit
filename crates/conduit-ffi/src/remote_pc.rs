//! Remote PC: the phone controls this computer (wire format in `conduit_protocol::remote_pc`).
//!
//! Input arrives as `remotepc.input` / `remotepc.control` pushes; the computer answers with
//! `remotepc.status` and shares its screen with `remotepc.frame` RPCs. The Linux app takes the
//! protocol types through a closure, the Mac app the exported mirror of them ([`RemotePcMessage`]).
//! Keystrokes and text are never logged: the protocol types redact their `Debug`, the exported ones
//! have none.

use crate::{ConduitClient, ConduitError, StateSubscription};
use conduit_protocol::remote_pc::{
    decode_input_batch, MediaAction, PointerButton, PowerAction, PressAction, RemoteControl, RemoteInput,
    RemotePcStatus, ScreenFrame, METHOD_REMOTE_PC_FRAME, METHOD_REMOTE_PC_STATUS, STATUS_GONE,
    TOPIC_REMOTE_PC_CONTROL, TOPIC_REMOTE_PC_INPUT,
};
use conduit_protocol::rpc::{Push, STATUS_OK};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

/// One message from the phone's Remote PC screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemotePcEvent {
    Input(Vec<RemoteInput>),
    Control(RemoteControl),
}

/// What the phone did with a shared-screen frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameAck {
    /// Shown; send the next one when due.
    Shown,
    /// The phone no longer shows the screen: stop sending.
    Gone,
}

/// Ends the push subscription when cancelled or dropped.
pub struct RemotePcSubscription {
    task: crate::FeedTask,
}

impl RemotePcSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

impl Drop for RemotePcSubscription {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Decodes one push; `None` for other topics and for malformed bodies (dropped, never logged).
pub fn decode_remote_pc_push(push: &Push) -> Option<RemotePcEvent> {
    match push.topic.as_str() {
        TOPIC_REMOTE_PC_INPUT => decode_input_batch(&push.body).ok().map(RemotePcEvent::Input),
        TOPIC_REMOTE_PC_CONTROL => RemoteControl::decode(&push.body).ok().map(RemotePcEvent::Control),
        _ => None,
    }
}

impl ConduitClient {
    /// Delivers Remote PC pushes in arrival order on a runtime thread for as long as the
    /// subscription lives. The subscription survives reconnects (it reads the transport's push
    /// bus, which outlives sessions).
    ///
    /// `None` where some were dropped: one of them may have let a key or button go, so whatever is held
    /// down has to be released.
    pub fn subscribe_remote_pc(
        &self,
        on_event: impl Fn(Option<RemotePcEvent>) + Send + Sync + 'static,
    ) -> RemotePcSubscription {
        RemotePcSubscription { task: self.remote_pc_feed(on_event) }
    }

    /// Calls `on_event` for each message, and with `None` where some were dropped.
    fn remote_pc_feed(&self, on_event: impl Fn(Option<RemotePcEvent>) + Send + Sync + 'static) -> crate::FeedTask {
        let mut rx = self.handle().subscribe_push();
        self.spawn_feed(async move {
            loop {
                match rx.recv().await {
                    Ok(push) => {
                        if let Some(ev) = decode_remote_pc_push(&push) {
                            on_event(Some(ev));
                        }
                    }
                    Err(RecvError::Lagged(_)) => on_event(None),
                    Err(RecvError::Closed) => break,
                }
            }
        })
    }

    /// Tells the phone whether it may control this computer and what works here.
    pub async fn remote_pc_send_status(&self, status: &RemotePcStatus) -> Result<(), ConduitError> {
        let body = status.encode().map_err(|_| ConduitError::InvalidArgument { reason: "malformed remote PC message".into() })?;
        let resp = self.handle().call(METHOD_REMOTE_PC_STATUS, body).await?;
        match resp.status {
            STATUS_OK => Ok(()),
            status => Err(ConduitError::Remote { status }),
        }
    }

    /// Sends one shared-screen frame and waits until the phone took it (natural pacing).
    pub async fn remote_pc_send_frame(&self, frame: &ScreenFrame) -> Result<FrameAck, ConduitError> {
        let body = frame.encode().map_err(|_| ConduitError::InvalidArgument { reason: "malformed remote PC message".into() })?;
        let resp = self.handle().call(METHOD_REMOTE_PC_FRAME, body).await?;
        match resp.status {
            STATUS_OK => Ok(FrameAck::Shown),
            STATUS_GONE => Ok(FrameAck::Gone),
            status => Err(ConduitError::Remote { status }),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// For the Mac app

/// One message from the phone's Remote PC screen. No `Debug`: it carries keystrokes.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePcMessage {
    /// The phone opened its Remote PC screen: answer with a status.
    Open,
    Close,
    /// Share the screen: longest edge in pixels, frames per second, JPEG quality (1..=100).
    ViewStart { max_edge: u16, fps: u8, quality: u8 },
    ViewStop,
    Input { events: Vec<RemotePcInput> },
    /// Some input was dropped, maybe the release of a button or a key: let go of everything.
    Missed,
}

/// One input event. No `Debug`: it carries keystrokes.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePcInput {
    /// Relative motion in desktop points.
    Move { dx: i16, dy: i16 },
    /// Fractions of the shared screen (0..=65535).
    MoveTo { x: u16, y: u16 },
    Button { button: RemotePcButton, press: RemotePcPress },
    /// 1/120 of a wheel notch; +dy scrolls down, +dx right.
    Scroll { dx: i16, dy: i16 },
    /// Linux evdev key code; `mods` (held around a tap): 1 Ctrl, 2 Shift, 4 Alt, 8 Super.
    Key { code: u16, press: RemotePcPress, mods: u8 },
    Text { text: String },
    Media { action: RemotePcMedia },
    Lock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePcButton {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePcPress {
    Up,
    Down,
    /// Down and up.
    Tap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemotePcMedia {
    PlayPause,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    Mute,
    Stop,
}

/// What this computer lets the phone do ([`RemotePcStatus`]).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RemotePcHostStatus {
    pub enabled: bool,
    pub controlling: bool,
    pub caps: u16,
    pub backend: String,
    pub detail: String,
}

/// Receives the messages in arrival order on a background thread.
#[uniffi::export(with_foreign)]
pub trait RemotePcListener: Send + Sync {
    fn on_remote_pc(&self, message: RemotePcMessage);
}

impl From<PressAction> for RemotePcPress {
    fn from(a: PressAction) -> Self {
        match a {
            PressAction::Up => Self::Up,
            PressAction::Down => Self::Down,
            PressAction::Tap => Self::Tap,
        }
    }
}

impl From<RemoteInput> for RemotePcInput {
    fn from(e: RemoteInput) -> Self {
        match e {
            RemoteInput::Move { dx, dy } => Self::Move { dx, dy },
            RemoteInput::MoveTo { x, y } => Self::MoveTo { x, y },
            RemoteInput::Button { button, action } => Self::Button {
                button: match button {
                    PointerButton::Left => RemotePcButton::Left,
                    PointerButton::Right => RemotePcButton::Right,
                    PointerButton::Middle => RemotePcButton::Middle,
                },
                press: action.into(),
            },
            RemoteInput::Scroll { dx, dy } => Self::Scroll { dx, dy },
            RemoteInput::Key { code, action, mods } => Self::Key { code, press: action.into(), mods },
            RemoteInput::Text(text) => Self::Text { text },
            RemoteInput::Media(a) => Self::Media {
                action: match a {
                    MediaAction::PlayPause => RemotePcMedia::PlayPause,
                    MediaAction::Next => RemotePcMedia::Next,
                    MediaAction::Previous => RemotePcMedia::Previous,
                    MediaAction::VolumeUp => RemotePcMedia::VolumeUp,
                    MediaAction::VolumeDown => RemotePcMedia::VolumeDown,
                    MediaAction::Mute => RemotePcMedia::Mute,
                    MediaAction::Stop => RemotePcMedia::Stop,
                },
            },
            RemoteInput::Power(PowerAction::Lock) => Self::Lock,
        }
    }
}

impl From<Option<RemotePcEvent>> for RemotePcMessage {
    fn from(e: Option<RemotePcEvent>) -> Self {
        match e {
            None => Self::Missed,
            Some(RemotePcEvent::Input(events)) => Self::Input { events: events.into_iter().map(Into::into).collect() },
            Some(RemotePcEvent::Control(c)) => match c {
                RemoteControl::Open => Self::Open,
                RemoteControl::Close => Self::Close,
                RemoteControl::ViewStart { max_edge, fps, quality } => Self::ViewStart { max_edge, fps, quality },
                RemoteControl::ViewStop => Self::ViewStop,
            },
        }
    }
}

#[uniffi::export]
impl ConduitClient {
    /// Delivers what the phone's Remote PC screen sends, across reconnects, until cancelled.
    pub fn subscribe_remote_pc_messages(&self, listener: Arc<dyn RemotePcListener>) -> Arc<StateSubscription> {
        Arc::new(StateSubscription { task: self.remote_pc_feed(move |ev| listener.on_remote_pc(ev.into())) })
    }

    /// Tells the phone whether it may control this computer and what works here.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_remote_pc_status(&self, status: RemotePcHostStatus) -> Result<(), ConduitError> {
        let RemotePcHostStatus { enabled, controlling, caps, backend, detail } = status;
        self.remote_pc_send_status(&RemotePcStatus { enabled, controlling, caps, backend, detail }).await
    }

    /// Sends one picture of the screen and waits until the phone took it. False: the phone no longer
    /// shows the screen.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_remote_pc_frame(&self, seq: u32, width: u16, height: u16, jpeg: Vec<u8>) -> Result<bool, ConduitError> {
        Ok(self.remote_pc_send_frame(&ScreenFrame { seq, width, height, jpeg }).await? == FrameAck::Shown)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::remote_pc::encode_input_batch;

    #[test]
    fn the_mac_gets_the_same_events() {
        let key = RemoteInput::Key { code: 46, action: PressAction::Tap, mods: 1 };
        let click = RemoteInput::Button { button: PointerButton::Right, action: PressAction::Down };
        let ev = RemotePcEvent::Input(vec![key, click, RemoteInput::Text("é".into()), RemoteInput::Power(PowerAction::Lock)]);
        let want = RemotePcMessage::Input {
            events: vec![
                RemotePcInput::Key { code: 46, press: RemotePcPress::Tap, mods: 1 },
                RemotePcInput::Button { button: RemotePcButton::Right, press: RemotePcPress::Down },
                RemotePcInput::Text { text: "é".into() },
                RemotePcInput::Lock,
            ],
        };
        assert!(RemotePcMessage::from(Some(ev)) == want);
        let view = RemoteControl::ViewStart { max_edge: 1600, fps: 4, quality: 60 };
        assert!(RemotePcMessage::from(Some(RemotePcEvent::Control(view))) == RemotePcMessage::ViewStart { max_edge: 1600, fps: 4, quality: 60 });
        assert!(RemotePcMessage::from(None) == RemotePcMessage::Missed, "a lost release must not leave a button down");
    }

    #[test]
    fn decodes_only_remote_pc_topics() {
        let body = encode_input_batch(&[RemoteInput::Media(MediaAction::Next)]).expect("encode");
        let input = Push { topic: TOPIC_REMOTE_PC_INPUT.into(), body };
        assert_eq!(decode_remote_pc_push(&input), Some(RemotePcEvent::Input(vec![RemoteInput::Media(MediaAction::Next)])));
        let ctl = Push { topic: TOPIC_REMOTE_PC_CONTROL.into(), body: RemoteControl::Open.encode() };
        assert_eq!(decode_remote_pc_push(&ctl), Some(RemotePcEvent::Control(RemoteControl::Open)));
        let other = Push { topic: "telemetry.battery".into(), body: vec![] };
        assert_eq!(decode_remote_pc_push(&other), None);
        let junk = Push { topic: TOPIC_REMOTE_PC_INPUT.into(), body: vec![1, 1, 99] };
        assert_eq!(decode_remote_pc_push(&junk), None);
    }

    #[test]
    fn subscription_without_a_phone_is_quiet_and_cancellable() {
        let client = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let sub = client.subscribe_remote_pc(|_| {});
        sub.cancel();
        drop(sub);
        client.shutdown();
    }
}
