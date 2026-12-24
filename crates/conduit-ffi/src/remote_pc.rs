//! Remote PC: the phone controls this computer (wire format in `conduit_protocol::remote_pc`).
//!
//! Rust-only (no UniFFI export, so the Swift bindings are unchanged): the Linux app is the only
//! host that applies phone input today. Input arrives as `remotepc.input` / `remotepc.control`
//! pushes; the computer answers with `remotepc.status` and shares its screen with
//! `remotepc.frame` RPCs. Keystrokes and text are never logged (their `Debug` is redacted).

use crate::{ConduitClient, ConduitError};
use conduit_protocol::remote_pc::{
    decode_input_batch, RemoteControl, RemoteInput, RemotePcStatus, ScreenFrame, METHOD_REMOTE_PC_FRAME,
    METHOD_REMOTE_PC_STATUS, STATUS_GONE, TOPIC_REMOTE_PC_CONTROL, TOPIC_REMOTE_PC_INPUT,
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
    pub fn subscribe_remote_pc(
        &self,
        on_event: impl Fn(RemotePcEvent) + Send + Sync + 'static,
    ) -> RemotePcSubscription {
        let mut rx = self.handle().subscribe_push();
        let on_event = Arc::new(on_event);
        let task = self.spawn_feed(async move {
            loop {
                match rx.recv().await {
                    Ok(push) => {
                        if let Some(ev) = decode_remote_pc_push(&push) {
                            on_event(ev);
                        }
                    }
                    // Input that is this late is stale anyway; carry on with the newest.
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => break,
                }
            }
        });
        RemotePcSubscription { task }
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

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_protocol::remote_pc::{encode_input_batch, MediaAction};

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
