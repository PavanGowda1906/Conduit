//! `sys.lan`: the phone's Wireless Mode and its reachable private addresses (see
//! [`conduit_protocol::lan`]).

use crate::error::TransportError;
use crate::manager::TransportHandle;
use conduit_protocol::{LanStatus, METHOD_SYS_LAN};

impl TransportHandle {
    /// Asked over the authenticated session. A phone that predates the call answers 404
    /// (`TransportError::Remote`).
    pub async fn sys_lan(&self) -> Result<LanStatus, TransportError> {
        let body = self.call_ok(METHOD_SYS_LAN, Vec::new()).await?;
        Ok(LanStatus::decode(&body)?)
    }
}
