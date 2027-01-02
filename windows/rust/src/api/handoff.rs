//! Send to Phone: open a link, or open a file this PC wrote below `/Download/Conduit/`.

use super::types::BridgeError;
use crate::core::{self, on_runtime};

/// Opens a web link (http or https only) in this PC's browser. Only after the user said so.
pub fn open_web_link(url: String) -> Result<(), BridgeError> {
    use conduit_host::open::{web_link, OpenError};
    web_link(&url).map_err(|e| match e {
        OpenError::NotALink => BridgeError::new(super::types::ErrorKind::InvalidArgument, e.to_string()),
        OpenError::Refused(_) => BridgeError::platform(e.to_string()),
    })
}

pub async fn handoff_open_url(url: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_open_url(url).await }).await
}

pub async fn handoff_open_file(vfs_path: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_open_file(vfs_path).await }).await
}
