//! Notification and permission payloads (Slice 2).
//!
//! Little-endian; `str` = `u16` length + UTF-8; `opt<str>` = `u8` present (0/1) + `str`; `bool` = `u8` 0/1.
//!
//! ```text
//! Record   key str | package str | app_label str | id i32 | tag opt<str> | post_time_ms i64 |
//!          flags u8 (bit0 ongoing, bit1 sensitive, bit2 media, bit3 silent, bit4 alerting) | title str | text str | n u8 | Action * n
//! Action   index u8 | title str | has_reply bool
//! Ref      key str | package str | id i32 | tag opt<str>
//!
//! notif.list       -> listener_bound bool | count u16 | Record * count
//! notif.reply      key str | text str
//! notif.action     key str | index u8
//! notif.dismiss    key str
//! notif.open       key str
//! notif.picture    key str -> PNG (<= 96 KiB), 404 when it has none
//! notif.clear      (empty)
//! sys.permissions  -> listener_granted bool | listener_bound bool | post_notifications bool | all_files bool
//!
//! PUSH notif.added / notif.updated  Record, and behind it how far it is when it runs (`notif/live.rs`)
//! PUSH notif.removed                Ref
//! PUSH notif.listener               bound bool
//! ```
//!
//! `Debug` output of every type carrying notification content is redacted so titles, bodies and
//! one-time codes can never reach a log through `{:?}`.

use crate::apps_camera::validate_icon_png;
use crate::error::ProtocolError;
use crate::rpc::Push;
use crate::wire::{put_opt_string, put_string, Reader};
use std::fmt;

mod live;
pub use live::{Live, LiveKind};

pub const METHOD_NOTIF_LIST: &str = "notif.list";
pub const METHOD_NOTIF_REPLY: &str = "notif.reply";
pub const METHOD_NOTIF_ACTION: &str = "notif.action";
pub const METHOD_NOTIF_DISMISS: &str = "notif.dismiss";
/// A tap on the alert: the phone opens what it is about. 409: it opens nothing.
pub const METHOD_NOTIF_OPEN: &str = "notif.open";
/// The picture an alert carries, such as the sender's.
pub const METHOD_NOTIF_PICTURE: &str = "notif.picture";
pub const METHOD_NOTIF_CLEAR: &str = "notif.clear";
pub const METHOD_SYS_PERMISSIONS: &str = "sys.permissions";

pub const TOPIC_NOTIF_ADDED: &str = "notif.added";
pub const TOPIC_NOTIF_UPDATED: &str = "notif.updated";
pub const TOPIC_NOTIF_REMOVED: &str = "notif.removed";
pub const TOPIC_NOTIF_LISTENER: &str = "notif.listener";

pub const MAX_KEY_LEN: usize = 1024;
pub const MAX_PACKAGE_LEN: usize = 255;
pub const MAX_LABEL_LEN: usize = 256;
pub const MAX_TAG_LEN: usize = 1024;
pub const MAX_TITLE_LEN: usize = 1024;
pub const MAX_BODY_LEN: usize = 4096;
pub const MAX_ACTION_TITLE_LEN: usize = 256;
pub const MAX_REPLY_LEN: usize = 4096;
pub const MAX_ACTIONS: usize = 16;
pub const MAX_PICTURE_LEN: usize = 96 * 1024;
/// Upper bound on records in one `notif.list` response (keeps the frame well under `MAX_PAYLOAD`).
pub const MAX_LIST_LEN: usize = 256;

const FLAG_ONGOING: u8 = 0x01;
const FLAG_SENSITIVE: u8 = 0x02;
const FLAG_MEDIA: u8 = 0x04;
const FLAG_SILENT: u8 = 0x08;
/// Bit 4: the phone posted this record as an alerting post (not `FLAG_ONLY_ALERT_ONCE` on an
/// update), so an identical re-post with a newer `post_time_ms` is a new alert. Older peers ignore
/// it; when clear, the record's bytes are exactly what they were before the bit existed.
pub const FLAG_ALERTING: u8 = 0x10;
/// Bit 5: the phone's own alert for a call that rings or goes on. Older peers ignore it, too.
pub const FLAG_CALL: u8 = 0x20;

#[derive(Clone, PartialEq, Eq)]
pub struct NotificationAction {
    /// Index into the Android `Notification.actions` array.
    pub index: u8,
    pub title: String,
    /// The action accepts free-form text through a `RemoteInput`.
    pub has_reply: bool,
}

impl fmt::Debug for NotificationAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationAction")
            .field("index", &self.index)
            .field("has_reply", &self.has_reply)
            .finish_non_exhaustive()
    }
}

impl NotificationAction {
    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        out.push(self.index);
        put_string(out, &self.title, MAX_ACTION_TITLE_LEN)?;
        out.push(u8::from(self.has_reply));
        Ok(())
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        Ok(Self { index: r.u8()?, title: r.string(MAX_ACTION_TITLE_LEN)?, has_reply: r.bool()? })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct NotificationRecord {
    /// Android `StatusBarNotification.key`; the handle for reply / action / dismiss.
    pub key: String,
    pub package: String,
    pub app_label: String,
    pub id: i32,
    pub tag: Option<String>,
    pub post_time_ms: i64,
    pub is_ongoing: bool,
    /// The app marked it `VISIBILITY_SECRET`.
    pub is_sensitive: bool,
    /// A `MediaStyle` transport row; `MediaState` already covers Now Playing, so it never toasts.
    pub is_media: bool,
    /// The phone files it as silent (importance LOW or below, not a conversation): never toasts.
    pub is_silent: bool,
    /// The post alerted on the phone (wire flag [`FLAG_ALERTING`]); an identical re-post with a
    /// newer post time toasts again. Phones that predate the bit always send `false`.
    pub is_alerting: bool,
    /// The alert of the app that makes this phone's calls, while one rings or goes on (wire flag [`FLAG_CALL`]).
    /// Phones that predate the bit always send `false`.
    pub is_call: bool,
    pub title: String,
    pub text: String,
    pub actions: Vec<NotificationAction>,
    /// It runs: how far it is, or its clock. Phones that predate it always send `None`.
    pub live: Option<Live>,
}

impl fmt::Debug for NotificationRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NotificationRecord")
            .field("package", &self.package)
            .field("id", &self.id)
            .field("post_time_ms", &self.post_time_ms)
            .field("is_ongoing", &self.is_ongoing)
            .field("is_sensitive", &self.is_sensitive)
            .field("is_media", &self.is_media)
            .field("is_silent", &self.is_silent)
            .field("is_alerting", &self.is_alerting)
            .field("is_call", &self.is_call)
            .field("actions", &self.actions.len())
            .field("live", &self.live)
            .finish_non_exhaustive()
    }
}

impl NotificationRecord {
    pub fn reference(&self) -> NotificationRef {
        NotificationRef {
            key: self.key.clone(),
            package: self.package.clone(),
            id: self.id,
            tag: self.tag.clone(),
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(64 + self.title.len() + self.text.len());
        self.encode_into(&mut out)?;
        if let Some(live) = &self.live {
            live.encode_into(&mut out)?;
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let mut rec = Self::decode_from(&mut r)?;
        rec.live = Live::behind_record(r);
        Ok(rec)
    }

    fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        if self.actions.len() > MAX_ACTIONS {
            return Err(ProtocolError::Malformed("too many actions"));
        }
        put_string(out, &self.key, MAX_KEY_LEN)?;
        put_string(out, &self.package, MAX_PACKAGE_LEN)?;
        put_string(out, &self.app_label, MAX_LABEL_LEN)?;
        out.extend_from_slice(&self.id.to_le_bytes());
        put_opt_string(out, self.tag.as_deref(), MAX_TAG_LEN)?;
        out.extend_from_slice(&self.post_time_ms.to_le_bytes());
        let mut flags = 0u8;
        if self.is_ongoing {
            flags |= FLAG_ONGOING;
        }
        if self.is_sensitive {
            flags |= FLAG_SENSITIVE;
        }
        if self.is_media {
            flags |= FLAG_MEDIA;
        }
        if self.is_silent {
            flags |= FLAG_SILENT;
        }
        if self.is_alerting {
            flags |= FLAG_ALERTING;
        }
        if self.is_call {
            flags |= FLAG_CALL;
        }
        out.push(flags);
        put_string(out, &self.title, MAX_TITLE_LEN)?;
        put_string(out, &self.text, MAX_BODY_LEN)?;
        // Bounded by MAX_ACTIONS above.
        out.push(self.actions.len() as u8);
        for a in &self.actions {
            a.encode_into(out)?;
        }
        Ok(())
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let key = r.string(MAX_KEY_LEN)?;
        let package = r.string(MAX_PACKAGE_LEN)?;
        let app_label = r.string(MAX_LABEL_LEN)?;
        let id = r.i32()?;
        let tag = r.opt_string(MAX_TAG_LEN)?;
        let post_time_ms = r.i64()?;
        // Unknown flag bits are ignored for forward compatibility.
        let flags = r.u8()?;
        let title = r.string(MAX_TITLE_LEN)?;
        let text = r.string(MAX_BODY_LEN)?;
        let n = usize::from(r.u8()?);
        if n > MAX_ACTIONS {
            return Err(ProtocolError::Malformed("too many actions"));
        }
        let mut actions = Vec::with_capacity(n);
        for _ in 0..n {
            actions.push(NotificationAction::decode_from(r)?);
        }
        if key.is_empty() || package.is_empty() {
            return Err(ProtocolError::Malformed("empty notification key or package"));
        }
        Ok(Self {
            key,
            package,
            app_label,
            id,
            tag,
            post_time_ms,
            is_ongoing: flags & FLAG_ONGOING != 0,
            is_sensitive: flags & FLAG_SENSITIVE != 0,
            is_media: flags & FLAG_MEDIA != 0,
            is_silent: flags & FLAG_SILENT != 0,
            is_alerting: flags & FLAG_ALERTING != 0,
            is_call: flags & FLAG_CALL != 0,
            title,
            text,
            actions,
            live: None,
        })
    }
}

/// Identity of a notification without its content (used for removals).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationRef {
    pub key: String,
    pub package: String,
    pub id: i32,
    pub tag: Option<String>,
}

impl NotificationRef {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(16 + self.key.len() + self.package.len());
        put_string(&mut out, &self.key, MAX_KEY_LEN)?;
        put_string(&mut out, &self.package, MAX_PACKAGE_LEN)?;
        out.extend_from_slice(&self.id.to_le_bytes());
        put_opt_string(&mut out, self.tag.as_deref(), MAX_TAG_LEN)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self {
            key: r.string(MAX_KEY_LEN)?,
            package: r.string(MAX_PACKAGE_LEN)?,
            id: r.i32()?,
            tag: r.opt_string(MAX_TAG_LEN)?,
        };
        r.finish_lenient();
        if v.key.is_empty() || v.package.is_empty() {
            return Err(ProtocolError::Malformed("empty notification key or package"));
        }
        Ok(v)
    }
}

/// Live notification events pushed by the phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationPushEvent {
    /// A key that was not active on the phone was posted.
    Added(NotificationRecord),
    /// An already-active key was re-posted.
    Updated(NotificationRecord),
    Removed(NotificationRef),
    /// The phone's `NotificationListenerService` connected (`true`) or disconnected (`false`).
    ListenerState { bound: bool },
}

impl NotificationPushEvent {
    pub fn to_push(&self) -> Result<Push, ProtocolError> {
        let (topic, body) = match self {
            Self::Added(r) => (TOPIC_NOTIF_ADDED, r.encode()?),
            Self::Updated(r) => (TOPIC_NOTIF_UPDATED, r.encode()?),
            Self::Removed(r) => (TOPIC_NOTIF_REMOVED, r.encode()?),
            Self::ListenerState { bound } => (TOPIC_NOTIF_LISTENER, vec![u8::from(*bound)]),
        };
        Ok(Push { topic: topic.to_owned(), body })
    }

    /// `Ok(None)` for pushes on unrelated topics.
    pub fn from_push(p: &Push) -> Result<Option<Self>, ProtocolError> {
        Ok(Some(match p.topic.as_str() {
            TOPIC_NOTIF_ADDED => Self::Added(NotificationRecord::decode(&p.body)?),
            TOPIC_NOTIF_UPDATED => Self::Updated(NotificationRecord::decode(&p.body)?),
            TOPIC_NOTIF_REMOVED => Self::Removed(NotificationRef::decode(&p.body)?),
            TOPIC_NOTIF_LISTENER => {
                let mut r = Reader::new(&p.body);
                let bound = r.bool()?;
                r.finish_lenient();
                Self::ListenerState { bound }
            }
            _ => return Ok(None),
        }))
    }
}

/// Body of the `notif.list` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationSnapshot {
    /// Whether the phone's listener service is bound. When `false` the list is not authoritative.
    pub listener_bound: bool,
    pub records: Vec<NotificationRecord>,
}

impl NotificationSnapshot {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.records.len() > MAX_LIST_LEN {
            return Err(ProtocolError::Malformed("too many notifications"));
        }
        let mut out = vec![u8::from(self.listener_bound)];
        out.extend_from_slice(&(self.records.len() as u16).to_le_bytes());
        for rec in &self.records {
            rec.encode_into(&mut out)?;
        }
        Live::encode_list(&self.records, &mut out)?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let listener_bound = r.bool()?;
        let n = usize::from(r.u16()?);
        if n > MAX_LIST_LEN {
            return Err(ProtocolError::Malformed("too many notifications"));
        }
        let mut records = Vec::with_capacity(n);
        for _ in 0..n {
            records.push(NotificationRecord::decode_from(&mut r)?);
        }
        Live::behind_list(r, &mut records);
        Ok(Self { listener_bound, records })
    }
}

/// Body of the `sys.permissions` response, as observed on the phone (never assumed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PermissionsState {
    pub notification_listener_granted: bool,
    pub notification_listener_bound: bool,
    pub post_notifications_granted: bool,
    pub all_files_access: bool,
}

impl PermissionsState {
    pub fn encode(&self) -> Vec<u8> {
        vec![
            u8::from(self.notification_listener_granted),
            u8::from(self.notification_listener_bound),
            u8::from(self.post_notifications_granted),
            u8::from(self.all_files_access),
        ]
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let v = Self {
            notification_listener_granted: r.bool()?,
            notification_listener_bound: r.bool()?,
            post_notifications_granted: r.bool()?,
            all_files_access: r.bool()?,
        };
        r.finish_lenient();
        Ok(v)
    }
}

fn check_key(key: &str) -> Result<(), ProtocolError> {
    if key.is_empty() {
        return Err(ProtocolError::Malformed("empty notification key"));
    }
    Ok(())
}

/// `notif.picture` response body: checked, as every picture from the phone is.
pub fn decode_picture(body: Vec<u8>) -> Result<Vec<u8>, ProtocolError> {
    if body.len() > MAX_PICTURE_LEN || validate_icon_png(&body).is_err() {
        return Err(ProtocolError::Malformed("invalid notification picture"));
    }
    Ok(body)
}

/// Request body of `notif.dismiss`, `notif.open` and `notif.picture`.
pub fn encode_key_request(key: &str) -> Result<Vec<u8>, ProtocolError> {
    check_key(key)?;
    let mut out = Vec::with_capacity(2 + key.len());
    put_string(&mut out, key, MAX_KEY_LEN)?;
    Ok(out)
}

/// `notif.reply` request body.
pub fn encode_reply_request(key: &str, text: &str) -> Result<Vec<u8>, ProtocolError> {
    check_key(key)?;
    if text.is_empty() {
        return Err(ProtocolError::Malformed("empty reply"));
    }
    let mut out = Vec::with_capacity(4 + key.len() + text.len());
    put_string(&mut out, key, MAX_KEY_LEN)?;
    put_string(&mut out, text, MAX_REPLY_LEN)?;
    Ok(out)
}

/// `notif.action` request body.
pub fn encode_action_request(key: &str, index: u8) -> Result<Vec<u8>, ProtocolError> {
    let mut out = encode_key_request(key)?;
    out.push(index);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> NotificationRecord {
        NotificationRecord {
            key: "0|com.example.chat|-559038737|thread:42|10123".into(),
            package: "com.example.chat".into(),
            app_label: "Chat".into(),
            id: 0xDEAD_BEEFu32 as i32,
            tag: Some("thread:42".into()),
            post_time_ms: 1_700_000_000_123,
            is_ongoing: false,
            is_sensitive: true,
            is_media: false,
            is_silent: false,
            is_alerting: false,
            is_call: false,
            title: "Ana".into(),
            text: "Code 482913".into(),
            actions: vec![
                NotificationAction { index: 0, title: "Reply".into(), has_reply: true },
                NotificationAction { index: 1, title: "Mark read".into(), has_reply: false },
            ],
            live: None,
        }
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Shared with the Android `NotificationCodecTest` so both codecs stay byte-identical.
    #[test]
    fn record_golden_bytes() {
        let bytes = sample().encode().expect("encode");
        let golden = include_str!("../testdata/notification_record.hex").trim();
        assert_eq!(hex(&bytes), golden);
        assert_eq!(NotificationRecord::decode(&bytes).expect("decode"), sample());
    }

    /// Bit 3 marks a silent row; older decoders ignore it, and nothing else in the record moves.
    #[test]
    fn silent_flag_is_bit3_and_roundtrips() {
        let plain = sample().encode().expect("encode");
        let mut silent = sample();
        silent.is_silent = true;
        let bytes = silent.encode().expect("encode");
        assert_eq!(bytes.len(), plain.len());
        let diff: Vec<usize> = (0..bytes.len()).filter(|&i| bytes[i] != plain[i]).collect();
        assert_eq!(diff.len(), 1);
        assert_eq!(bytes[diff[0]] ^ plain[diff[0]], 0x08);
        assert_eq!(NotificationRecord::decode(&bytes).expect("decode"), silent);
        // An unknown future bit is ignored.
        let mut future = plain.clone();
        future[diff[0]] |= 0x80;
        assert_eq!(NotificationRecord::decode(&future).expect("decode"), sample());
    }

    /// Bit 4 marks an alerting post. It adds no field: the record keeps its length, only the
    /// flags byte changes, older decoders ignore it and a clear bit leaves the golden bytes alone.
    #[test]
    fn alerting_flag_is_bit4_and_keeps_the_layout() {
        assert_eq!(FLAG_ALERTING, 0x10);
        let plain = sample().encode().expect("encode");
        let mut alerting = sample();
        alerting.is_alerting = true;
        let bytes = alerting.encode().expect("encode");
        assert_eq!(bytes.len(), plain.len());
        let diff: Vec<usize> = (0..bytes.len()).filter(|&i| bytes[i] != plain[i]).collect();
        assert_eq!(diff.len(), 1);
        assert_eq!(bytes[diff[0]] ^ plain[diff[0]], FLAG_ALERTING);
        assert_eq!(NotificationRecord::decode(&bytes).expect("decode"), alerting);
        // A decoder that predates the bit (masking only bits 0-3) still sees the same record.
        let mut as_old_peer = NotificationRecord::decode(&bytes).expect("decode");
        as_old_peer.is_alerting = false;
        assert_eq!(as_old_peer, sample());
        // Alerting and silent are independent bits.
        alerting.is_silent = true;
        let both = alerting.encode().expect("encode");
        assert_eq!(both[diff[0]] ^ plain[diff[0]], FLAG_ALERTING | 0x08);
        assert_eq!(NotificationRecord::decode(&both).expect("decode"), alerting);
    }

    #[test]
    fn call_flag_is_bit5_and_keeps_the_layout() {
        assert_eq!(FLAG_CALL, 0x20);
        let plain = sample().encode().expect("encode");
        let call = NotificationRecord { is_call: true, ..sample() };
        let bytes = call.encode().expect("encode");
        let diff: Vec<usize> = (0..bytes.len()).filter(|&i| bytes[i] != plain[i]).collect();
        assert_eq!((bytes.len(), diff.len()), (plain.len(), 1));
        assert_eq!(bytes[diff[0]] ^ plain[diff[0]], FLAG_CALL);
        assert_eq!(NotificationRecord::decode(&bytes).expect("decode"), call);
    }

    #[test]
    fn push_events_roundtrip() {
        let rec = sample();
        let mut no_tag = sample();
        no_tag.tag = None;
        for ev in [
            NotificationPushEvent::Added(rec.clone()),
            NotificationPushEvent::Updated(no_tag),
            NotificationPushEvent::Removed(rec.reference()),
            NotificationPushEvent::ListenerState { bound: true },
        ] {
            let push = ev.to_push().expect("push");
            assert_eq!(NotificationPushEvent::from_push(&push).expect("decode"), Some(ev));
        }
        let other = Push { topic: "sys.other".into(), body: vec![] };
        assert_eq!(NotificationPushEvent::from_push(&other).expect("other"), None);
    }

    #[test]
    fn snapshot_and_permissions_roundtrip() {
        let snap = NotificationSnapshot { listener_bound: true, records: vec![sample(), sample()] };
        assert_eq!(NotificationSnapshot::decode(&snap.encode().expect("enc")).expect("dec"), snap);
        let empty = NotificationSnapshot { listener_bound: false, records: vec![] };
        assert_eq!(empty.encode().expect("enc"), [0, 0, 0]);
        let p = PermissionsState {
            notification_listener_granted: true,
            notification_listener_bound: false,
            post_notifications_granted: true,
            all_files_access: false,
        };
        assert_eq!(p.encode(), [1, 0, 1, 0]);
        assert_eq!(PermissionsState::decode(&p.encode()).expect("dec"), p);
    }

    #[test]
    fn rejects_malformed() {
        let mut bytes = sample().encode().expect("enc");
        bytes.push(0xAA);
        assert_eq!(NotificationRecord::decode(&bytes).expect("tail ignored"), sample(), "tail ignored");
        let bytes = sample().encode().expect("enc");
        assert!(NotificationRecord::decode(&bytes[..bytes.len() - 1]).is_err(), "truncated");
        assert!(PermissionsState::decode(&[1, 2, 0, 0]).is_err(), "non-bool");
        assert!(NotificationSnapshot::decode(&[1, 0xFF, 0xFF]).is_err(), "count over limit");
        let mut many = sample();
        many.actions = vec![many.actions[0].clone(); MAX_ACTIONS + 1];
        assert!(many.encode().is_err());
        assert!(encode_reply_request("k", "").is_err());
        assert!(encode_key_request("").is_err());
    }

    #[test]
    fn request_bodies() {
        assert_eq!(encode_key_request("ab").expect("k"), [2, 0, b'a', b'b']);
        assert_eq!(encode_action_request("ab", 3).expect("a"), [2, 0, b'a', b'b', 3]);
        assert_eq!(encode_reply_request("k", "hi").expect("r"), [1, 0, b'k', 2, 0, b'h', b'i']);
    }

    #[test]
    fn a_picture_is_a_small_png() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2];
        assert_eq!(decode_picture(png.clone()).expect("png"), png);
        png.resize(MAX_PICTURE_LEN + 1, 0);
        assert!(decode_picture(png).is_err(), "too large");
        for bad in [vec![], vec![0xFF, 0xD8, 0xFF, 0xE0], b"<svg/>".to_vec()] {
            assert!(decode_picture(bad).is_err());
        }
    }

    #[test]
    fn debug_output_never_contains_content() {
        let s = format!("{:?}", NotificationPushEvent::Added(sample()));
        assert!(!s.contains("482913") && !s.contains("Ana") && !s.contains("Reply"), "{s}");
    }
}
