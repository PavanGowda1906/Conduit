//! Remote PC: the phone controls this PC, after a yes here for each session (see `crate::remote_pc`).

use super::types::BridgeError;
use crate::frb_generated::StreamSink;
use crate::remote_pc::{self, News};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePcNews {
    /// The phone opened its Remote PC page and waits.
    Asks,
    AskOver,
    Live,
    Ended,
}

/// Follows the phone. A new call replaces the old stream.
pub fn watch_remote_pc(sink: StreamSink<RemotePcNews>) -> Result<(), BridgeError> {
    remote_pc::listen(move |n| {
        let _ = sink.add(match n {
            News::Asks => RemotePcNews::Asks,
            News::AskOver => RemotePcNews::AskOver,
            News::Live => RemotePcNews::Live,
            News::Ended => RemotePcNews::Ended,
        });
    })
}

/// The user's yes, for this session. Whether the phone's page is open already.
pub async fn allow_remote_pc(monitor: u32) -> Result<bool, BridgeError> {
    remote_pc::allow(monitor)
}

/// Ends the session, or declines.
pub async fn end_remote_pc() {
    remote_pc::end();
}
