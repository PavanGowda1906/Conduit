//! Send to Phone: open a link, or open a file this PC wrote below `/Download/Conduit/`.

use super::types::BridgeError;
use crate::core::{self, on_runtime};

pub async fn handoff_open_url(url: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_open_url(url).await }).await
}

pub async fn handoff_open_file(vfs_path: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.handoff_open_file(vfs_path).await }).await
}
