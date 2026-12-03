//! Typed notification / permission RPCs on top of [`TransportHandle::call`].

use crate::error::TransportError;
use crate::manager::TransportHandle;
use conduit_protocol::notif::{
    encode_action_request, encode_key_request, encode_reply_request, METHOD_NOTIF_ACTION,
    METHOD_NOTIF_CLEAR, METHOD_NOTIF_DISMISS, METHOD_NOTIF_LIST, METHOD_NOTIF_REPLY,
    METHOD_SYS_PERMISSIONS,
};
use conduit_protocol::rpc::STATUS_OK;
use conduit_protocol::{NotificationSnapshot, PermissionsState};

impl TransportHandle {
    pub(crate) async fn call_ok(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, body).await?;
        if resp.status == STATUS_OK {
            Ok(resp.body)
        } else {
            Err(TransportError::Remote(resp.status))
        }
    }

    /// Current notifications on the phone plus whether its listener is bound.
    pub async fn notif_list(&self) -> Result<NotificationSnapshot, TransportError> {
        let body = self.call_ok(METHOD_NOTIF_LIST, Vec::new()).await?;
        Ok(NotificationSnapshot::decode(&body)?)
    }

    /// Sends `text` through the notification's first free-form `RemoteInput` action.
    pub async fn notif_reply(&self, key: &str, text: &str) -> Result<(), TransportError> {
        self.call_ok(METHOD_NOTIF_REPLY, encode_reply_request(key, text)?).await.map(drop)
    }

    /// Fires the non-reply action at `index` in the notification's action list.
    pub async fn notif_action(&self, key: &str, index: u8) -> Result<(), TransportError> {
        self.call_ok(METHOD_NOTIF_ACTION, encode_action_request(key, index)?).await.map(drop)
    }

    pub async fn notif_dismiss(&self, key: &str) -> Result<(), TransportError> {
        self.call_ok(METHOD_NOTIF_DISMISS, encode_key_request(key)?).await.map(drop)
    }

    /// Clears every clearable notification on the phone.
    pub async fn notif_clear(&self) -> Result<(), TransportError> {
        self.call_ok(METHOD_NOTIF_CLEAR, Vec::new()).await.map(drop)
    }

    pub async fn sys_permissions(&self) -> Result<PermissionsState, TransportError> {
        let body = self.call_ok(METHOD_SYS_PERMISSIONS, Vec::new()).await?;
        Ok(PermissionsState::decode(&body)?)
    }
}
