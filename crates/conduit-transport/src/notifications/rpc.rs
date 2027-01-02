//! Typed notification / permission RPCs on top of [`TransportHandle::call`].

use crate::error::TransportError;
use crate::manager::TransportHandle;
use conduit_protocol::notif::{
    decode_picture, encode_action_request, encode_key_request, encode_reply_request, METHOD_NOTIF_ACTION,
    METHOD_NOTIF_DISMISS, METHOD_NOTIF_LIST, METHOD_NOTIF_OPEN, METHOD_NOTIF_PICTURE, METHOD_NOTIF_REPLY,
    METHOD_SYS_PERMISSIONS,
};
use conduit_protocol::{NotificationSnapshot, PermissionsState};

impl TransportHandle {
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

    /// A tap on the alert, on the phone.
    pub async fn notif_open(&self, key: &str) -> Result<(), TransportError> {
        self.call_ok(METHOD_NOTIF_OPEN, encode_key_request(key)?).await.map(drop)
    }

    /// The alert's own picture as PNG, such as the sender's. `Remote(404)`: it has none, or the phone app is older.
    pub async fn notif_picture(&self, key: &str) -> Result<Vec<u8>, TransportError> {
        Ok(decode_picture(self.call_ok(METHOD_NOTIF_PICTURE, encode_key_request(key)?).await?)?)
    }

    pub async fn sys_permissions(&self) -> Result<PermissionsState, TransportError> {
        let body = self.call_ok(METHOD_SYS_PERMISSIONS, Vec::new()).await?;
        Ok(PermissionsState::decode(&body)?)
    }
}
