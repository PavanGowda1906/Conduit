//! Phone notifications: live feed, list, reply / action / dismiss, sensitive-app redaction.
//! Content stays in memory: nothing here is logged.

use super::types::BridgeError;
use crate::core::{self, on_runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::NotificationListener;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifAction {
    pub index: u8,
    pub title: String,
    pub has_reply: bool,
}

/// A phone notification. When `redacted`, title/text/otp are empty (redaction happens in Rust).
#[derive(Clone, PartialEq, Eq)]
pub struct Notif {
    pub key: String,
    pub package: String,
    pub app_label: String,
    pub post_time_ms: i64,
    pub is_ongoing: bool,
    pub is_silent: bool,
    /// The phone's own alert for a call.
    pub is_call: bool,
    pub is_sensitive: bool,
    pub redacted: bool,
    pub title: String,
    pub text: String,
    pub otp: Option<String>,
    pub actions: Vec<NotifAction>,
}

impl std::fmt::Debug for Notif {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Notif").field("package", &self.package).field("redacted", &self.redacted).finish_non_exhaustive()
    }
}

impl From<conduit_ffi::NotificationItem> for Notif {
    fn from(n: conduit_ffi::NotificationItem) -> Self {
        Self {
            key: n.key,
            package: n.package,
            app_label: n.app_label,
            post_time_ms: n.post_time_ms,
            is_ongoing: n.is_ongoing,
            is_silent: n.is_silent,
            is_call: n.is_call,
            is_sensitive: n.is_sensitive,
            redacted: n.redacted,
            title: n.title,
            text: n.text,
            otp: n.otp,
            actions: n
                .actions
                .into_iter()
                .map(|a| NotifAction { index: a.index, title: a.title, has_reply: a.has_reply })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifEventKind {
    /// New content that should alert (`item`).
    Toast,
    /// Recorded without alerting (`item`).
    Changed,
    /// Gone from the phone (`key`).
    Removed,
    /// A re-sync completed (`items`, `listener_bound`).
    Synced,
    /// The phone's listener connected or disconnected (`listener_bound`).
    ListenerChanged,
    /// The list stopped being live (`stale_sync_failed`).
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifEvent {
    pub kind: NotifEventKind,
    pub item: Option<Notif>,
    pub key: Option<String>,
    pub items: Vec<Notif>,
    pub listener_bound: bool,
    /// For `Stale`: true = the list could not be read (retrying), false = disconnected.
    pub stale_sync_failed: bool,
}

impl NotifEvent {
    fn base(kind: NotifEventKind) -> Self {
        Self { kind, item: None, key: None, items: vec![], listener_bound: false, stale_sync_failed: false }
    }
}

impl From<conduit_ffi::NotificationEvent> for NotifEvent {
    fn from(e: conduit_ffi::NotificationEvent) -> Self {
        use conduit_ffi::NotificationEvent as E;
        match e {
            E::Toast { item } => Self { item: Some(item.into()), ..Self::base(NotifEventKind::Toast) },
            E::Changed { item } => Self { item: Some(item.into()), ..Self::base(NotifEventKind::Changed) },
            E::Removed { key } => Self { key: Some(key), ..Self::base(NotifEventKind::Removed) },
            E::Synced { list } => Self {
                items: list.items.into_iter().map(Notif::from).collect(),
                listener_bound: list.listener_bound,
                ..Self::base(NotifEventKind::Synced)
            },
            E::ListenerChanged { bound } => Self { listener_bound: bound, ..Self::base(NotifEventKind::ListenerChanged) },
            E::Stale { reason } => Self {
                stale_sync_failed: matches!(reason, conduit_ffi::NotificationStaleReason::SyncFailed),
                ..Self::base(NotifEventKind::Stale)
            },
        }
    }
}

struct Forwarder(StreamSink<NotifEvent>);

impl NotificationListener for Forwarder {
    fn on_event(&self, event: conduit_ffi::NotificationEvent) {
        let _ = self.0.add(event.into());
    }
}

/// Live, deduplicated notification events (re-syncs on every connect). Replaces any previous stream.
pub fn watch_notifications(sink: StreamSink<NotifEvent>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_notifications(Arc::new(Forwarder(sink)));
    core::lock()?.replace_sub("notifications", sub);
    Ok(())
}

pub fn set_hide_sensitive_apps(enabled: bool) -> Result<(), BridgeError> {
    core::client()?.set_hide_sensitive_apps(enabled);
    Ok(())
}

pub async fn reply_notification(key: String, text: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.reply_notification(key, text).await }).await
}

pub async fn invoke_notification_action(key: String, index: u8) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.invoke_notification_action(key, index).await }).await
}

pub async fn dismiss_notification(key: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.dismiss_notification(key).await }).await
}

/// Local one-time-code extraction (Test Alert).
#[flutter_rust_bridge::frb(sync)]
pub fn extract_otp(title: String, text: String) -> Option<String> {
    conduit_ffi::extract_otp(title, text)
}
