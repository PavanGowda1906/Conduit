//! Desktop notifications through `org.freedesktop.Notifications` (mako, swaync, dunst, GNOME
//! Shell, Plasma). The Linux counterpart of the macOS floating toast panels.
//!
//! - Phone app icons arrive as PNG and are sent as the `image-data` hint (decoded in memory, no
//!   file on disk).
//! - Inline reply uses the KDE extension that swaync and Plasma implement: the `inline-reply`
//!   action plus the `NotificationReplied(id, text)` signal. It is offered only when the server
//!   lists the `inline-reply` capability; otherwise the caller falls back to an action.
//! - Signals are filtered to the ids this notifier created (servers often broadcast them).
//!
//! Notification text and reply text are never logged; [`Alert`]'s `Debug` prints lengths only.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tokio::sync::broadcast;
use tokio::task::JoinHandle;
use zbus::Connection;
use zvariant::Value;

use crate::dbus;

pub(crate) const BUS_NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";
/// Action key of the KDE inline-reply extension.
pub const INLINE_REPLY_ACTION: &str = "inline-reply";
/// Action key servers invoke when the notification body is clicked.
pub const DEFAULT_ACTION: &str = "default";
/// Largest icon accepted for decoding (bytes of PNG, and pixels per side).
const MAX_ICON_BYTES: usize = 2 * 1024 * 1024;
const MAX_ICON_SIDE: u32 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    #[error("no notification daemon is running")]
    NoDaemon,
    #[error("notification D-Bus error: {0}")]
    DBus(#[from] zbus::Error),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl Urgency {
    fn byte(self) -> u8 {
        match self {
            Urgency::Low => 0,
            Urgency::Normal => 1,
            Urgency::Critical => 2,
        }
    }
}

/// One notification. `actions` are `(key, label)` pairs; include `("default", "")` to get a
/// click on the body as an [`NotifierEvent::Action`].
#[derive(Clone, Default)]
pub struct Alert {
    pub app_name: String,
    pub summary: String,
    pub body: String,
    pub icon_png: Option<Vec<u8>>,
    pub actions: Vec<(String, String)>,
    /// Ask for an inline reply field (only honoured when the server supports it).
    pub inline_reply: bool,
    pub urgency: Urgency,
    /// Id of a notification to replace, or 0.
    pub replaces_id: u32,
    /// Milliseconds; `-1` lets the server decide, `0` never expires. `Default` gives 0, which
    /// [`Notifier::show`] treats as "server default" unless `persistent` is set.
    pub expire_timeout_ms: i32,
    /// Keep the notification until dismissed (expire timeout 0).
    pub persistent: bool,
    /// Stays when one of its buttons is pressed (servers that know the `resident` hint).
    pub resident: bool,
    /// Placeholder for the inline reply field.
    pub reply_placeholder: Option<String>,
    /// How far something is, 0 to 100: servers that know the `value` hint draw a bar.
    pub progress: Option<u8>,
}

impl std::fmt::Debug for Alert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Alert")
            .field("app_name_len", &self.app_name.len())
            .field("summary_len", &self.summary.len())
            .field("body_len", &self.body.len())
            .field("icon_len", &self.icon_png.as_ref().map(Vec::len))
            .field("actions", &self.actions.len())
            .field("inline_reply", &self.inline_reply)
            .field("urgency", &self.urgency)
            .field("replaces_id", &self.replaces_id)
            .finish()
    }
}

/// What the user did with one of our notifications. `Debug` hides reply text.
#[derive(Clone, PartialEq, Eq)]
pub enum NotifierEvent {
    Action { id: u32, key: String },
    Reply { id: u32, text: String },
    Closed { id: u32 },
}

impl std::fmt::Debug for NotifierEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotifierEvent::Action { id, key } => write!(f, "Action {{ id: {id}, key: {key:?} }}"),
            NotifierEvent::Reply { id, text } => write!(f, "Reply {{ id: {id}, text_len: {} }}", text.len()),
            NotifierEvent::Closed { id } => write!(f, "Closed {{ id: {id} }}"),
        }
    }
}

/// `GetServerInformation`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub spec_version: String,
}

pub struct Notifier {
    conn: Connection,
    available: bool,
    capabilities: Vec<String>,
    server: Option<ServerInfo>,
    events: broadcast::Sender<NotifierEvent>,
    ours: Arc<Mutex<HashSet<u32>>>,
    listeners: Vec<JoinHandle<()>>,
}

impl Drop for Notifier {
    fn drop(&mut self) {
        for task in &self.listeners {
            task.abort();
        }
    }
}

impl Notifier {
    /// Connects to the session bus and subscribes to the notification signals. Succeeds without
    /// a notification daemon (then [`available`](Self::available) is false and
    /// [`show`](Self::show) fails with `NoDaemon`); call [`refresh`](Self::refresh) after one
    /// starts. Must run inside a tokio runtime.
    pub async fn connect() -> Result<Notifier, NotifyError> {
        let conn = Connection::session().await?;
        let (events, _) = broadcast::channel(64);
        let ours = Arc::new(Mutex::new(HashSet::new()));
        let mut notifier = Notifier {
            conn,
            available: false,
            capabilities: Vec::new(),
            server: None,
            events,
            ours,
            listeners: Vec::new(),
        };
        notifier.refresh().await;
        notifier.subscribe().await?;
        Ok(notifier)
    }

    /// Re-probes the daemon and its capabilities.
    pub async fn refresh(&mut self) {
        self.available = dbus::name_available(&self.conn, BUS_NAME).await;
        self.capabilities.clear();
        self.server = None;
        if !self.available {
            return;
        }
        let Ok(proxy) = self.proxy().await else { return };
        let caps: zbus::Result<Vec<String>> = proxy.call("GetCapabilities", &()).await;
        if let Ok(caps) = caps {
            self.capabilities = caps;
        }
        let info: zbus::Result<(String, String, String, String)> = proxy.call("GetServerInformation", &()).await;
        if let Ok((name, vendor, version, spec_version)) = info {
            self.server = Some(ServerInfo { name, vendor, version, spec_version });
        }
    }

    async fn proxy(&self) -> zbus::Result<zbus::Proxy<'static>> {
        dbus::proxy(&self.conn, BUS_NAME, PATH, IFACE).await
    }

    async fn subscribe(&mut self) -> zbus::Result<()> {
        let proxy = self.proxy().await?;
        for signal in ["ActionInvoked", "NotificationReplied", "NotificationClosed"] {
            let mut stream = proxy.receive_signal(signal).await?;
            let tx = self.events.clone();
            let ours = Arc::clone(&self.ours);
            self.listeners.push(tokio::spawn(async move {
                while let Some(msg) = stream.next().await {
                    let body = msg.body();
                    let event = match signal {
                        "ActionInvoked" => body
                            .deserialize::<(u32, String)>()
                            .ok()
                            .map(|(id, key)| NotifierEvent::Action { id, key }),
                        "NotificationReplied" => body
                            .deserialize::<(u32, String)>()
                            .ok()
                            .map(|(id, text)| NotifierEvent::Reply { id, text }),
                        _ => body.deserialize::<(u32, u32)>().ok().map(|(id, _reason)| NotifierEvent::Closed { id }),
                    };
                    let Some(event) = event else { continue };
                    if let Some(event) = filter_ours(&ours, event) {
                        // No receivers is fine: nobody is listening right now.
                        let _ = tx.send(event);
                    }
                }
            }));
        }
        Ok(())
    }

    /// A notification daemon is running or D-Bus activatable.
    pub fn available(&self) -> bool {
        self.available
    }

    /// The server's capability strings (`body`, `actions`, `inline-reply`, ...).
    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    pub fn server_info(&self) -> Option<&ServerInfo> {
        self.server.as_ref()
    }

    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    pub fn supports_inline_reply(&self) -> bool {
        self.supports(INLINE_REPLY_ACTION)
    }

    /// A new subscription to user actions on our notifications.
    pub fn events(&self) -> broadcast::Receiver<NotifierEvent> {
        self.events.subscribe()
    }

    /// Shows (or replaces) a notification and returns its id.
    pub async fn show(&self, alert: &Alert) -> Result<u32, NotifyError> {
        if !self.available {
            return Err(NotifyError::NoDaemon);
        }
        let actions = action_list(alert, self.supports_inline_reply(), self.supports("actions"));
        let mut hints: HashMap<&str, Value<'_>> = HashMap::new();
        hints.insert("urgency", Value::U8(alert.urgency.byte()));
        if alert.inline_reply && self.supports_inline_reply() {
            let placeholder = alert.reply_placeholder.clone().unwrap_or_else(|| "Reply".to_owned());
            hints.insert("x-kde-reply-placeholder-text", Value::from(placeholder));
        }
        if alert.resident {
            hints.insert("resident", Value::Bool(true));
        }
        if let Some(p) = alert.progress {
            hints.insert("value", Value::I32(i32::from(p.min(100))));
        }
        if let Some(icon) = alert.icon_png.as_deref().and_then(decode_icon) {
            hints.insert(
                "image-data",
                Value::from((
                    icon.width,
                    icon.height,
                    icon.rowstride,
                    icon.has_alpha,
                    8i32,
                    icon.channels,
                    icon.data,
                )),
            );
        }
        let timeout = if alert.persistent {
            0
        } else if alert.expire_timeout_ms == 0 {
            -1
        } else {
            alert.expire_timeout_ms
        };
        // The summary is plain text per the spec; the body is markup when the server says so,
        // and phone text must never be read as markup there.
        let body = if self.supports("body-markup") {
            std::borrow::Cow::Owned(escape_markup(&alert.body))
        } else {
            std::borrow::Cow::Borrowed(alert.body.as_str())
        };
        let proxy = self.proxy().await?;
        let id: u32 = proxy
            .call(
                "Notify",
                &(
                    alert.app_name.as_str(),
                    alert.replaces_id,
                    "",
                    alert.summary.as_str(),
                    body.as_ref(),
                    actions,
                    hints,
                    timeout,
                ),
            )
            .await?;
        if let Ok(mut ours) = self.ours.lock() {
            ours.insert(id);
        }
        Ok(id)
    }

    /// Closes a notification. Closing one that is already gone is not an error.
    pub async fn close(&self, id: u32) -> Result<(), NotifyError> {
        if !self.available {
            return Ok(());
        }
        let proxy = self.proxy().await?;
        proxy.call_method("CloseNotification", &id).await?;
        Ok(())
    }
}

/// Escapes text for a server with the `body-markup` capability (`&`, `<`, `>`, `'`, `"`).
pub fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// Keeps events for ids we created; `Closed` also forgets the id.
fn filter_ours(ours: &Mutex<HashSet<u32>>, event: NotifierEvent) -> Option<NotifierEvent> {
    let Ok(mut set) = ours.lock() else { return None };
    match &event {
        NotifierEvent::Closed { id } => set.remove(id).then_some(event),
        NotifierEvent::Action { id, .. } | NotifierEvent::Reply { id, .. } => set.contains(id).then_some(event),
    }
}

/// The flat `as` action list: `key, label, key, label, ...`. Actions are dropped entirely when
/// the server does not support them; the inline-reply action is added when asked and supported.
fn action_list(alert: &Alert, inline_reply_supported: bool, actions_supported: bool) -> Vec<String> {
    let mut out = Vec::new();
    if actions_supported {
        for (key, label) in &alert.actions {
            if key == INLINE_REPLY_ACTION {
                continue;
            }
            out.push(key.clone());
            out.push(label.clone());
        }
    }
    if alert.inline_reply && inline_reply_supported {
        out.push(INLINE_REPLY_ACTION.to_owned());
        out.push("Reply".to_owned());
    }
    out
}

/// Raw pixels for the `image-data` hint (`iiibiiay`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconData {
    pub width: i32,
    pub height: i32,
    pub rowstride: i32,
    pub has_alpha: bool,
    pub channels: i32,
    pub data: Vec<u8>,
}

/// Decodes a PNG into 8-bit RGB or RGBA rows. `None` for anything invalid or too large.
pub fn decode_icon(png_bytes: &[u8]) -> Option<IconData> {
    if png_bytes.len() > MAX_ICON_BYTES {
        return None;
    }
    let mut decoder = png::Decoder::new(png_bytes);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    decoder.set_limits(png::Limits { bytes: 16 * 1024 * 1024 });
    let mut reader = decoder.read_info().ok()?;
    {
        let info = reader.info();
        if info.width == 0 || info.height == 0 || info.width > MAX_ICON_SIDE || info.height > MAX_ICON_SIDE {
            return None;
        }
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut buf).ok()?;
    if frame.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (width, height) = (frame.width as usize, frame.height as usize);
    let line = frame.line_size;
    let (channels, has_alpha) = match frame.color_type {
        png::ColorType::Rgb | png::ColorType::Grayscale => (3usize, false),
        png::ColorType::Rgba | png::ColorType::GrayscaleAlpha => (4usize, true),
        png::ColorType::Indexed => return None, // EXPAND turns palettes into RGB(A)
    };
    let mut data = Vec::with_capacity(width * height * channels);
    for row in 0..height {
        let src = buf.get(row * line..row * line + line)?;
        match frame.color_type {
            png::ColorType::Rgb | png::ColorType::Rgba => data.extend_from_slice(src.get(..width * channels)?),
            png::ColorType::Grayscale => {
                for &g in src.get(..width)? {
                    data.extend_from_slice(&[g, g, g]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for px in src.get(..width * 2)?.chunks(2) {
                    if let [g, a] = *px {
                        data.extend_from_slice(&[g, g, g, a]);
                    }
                }
            }
            png::ColorType::Indexed => return None,
        }
    }
    Some(IconData {
        width: i32::try_from(width).ok()?,
        height: i32::try_from(height).ok()?,
        rowstride: i32::try_from(width * channels).ok()?,
        has_alpha,
        channels: channels as i32,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_png(w: u32, h: u32, color: png::ColorType, pixels: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(color);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(pixels).unwrap();
        }
        out
    }

    #[test]
    fn decodes_rgba_and_gray() {
        let rgba = encode_png(2, 1, png::ColorType::Rgba, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let icon = decode_icon(&rgba).unwrap();
        assert_eq!((icon.width, icon.height, icon.rowstride, icon.channels), (2, 1, 8, 4));
        assert!(icon.has_alpha);
        assert_eq!(icon.data, vec![1, 2, 3, 4, 5, 6, 7, 8]);

        let gray = encode_png(2, 2, png::ColorType::Grayscale, &[10, 20, 30, 40]);
        let icon = decode_icon(&gray).unwrap();
        assert_eq!((icon.rowstride, icon.channels, icon.has_alpha), (6, 3, false));
        assert_eq!(&icon.data[..6], &[10, 10, 10, 20, 20, 20]);

        let ga = encode_png(1, 1, png::ColorType::GrayscaleAlpha, &[9, 200]);
        assert_eq!(decode_icon(&ga).unwrap().data, vec![9, 9, 9, 200]);
    }

    #[test]
    fn rejects_garbage_and_huge() {
        assert!(decode_icon(b"not a png").is_none());
        let big = encode_png(MAX_ICON_SIDE + 1, 1, png::ColorType::Grayscale, &vec![0; MAX_ICON_SIDE as usize + 1]);
        assert!(decode_icon(&big).is_none());
    }

    #[test]
    fn actions_flatten_and_inline_reply() {
        let alert = Alert {
            actions: vec![("default".into(), "".into()), ("mark-read".into(), "Mark read".into())],
            inline_reply: true,
            ..Alert::default()
        };
        assert_eq!(
            action_list(&alert, true, true),
            vec!["default", "", "mark-read", "Mark read", "inline-reply", "Reply"]
        );
        assert_eq!(action_list(&alert, false, true), vec!["default", "", "mark-read", "Mark read"]);
        assert!(action_list(&alert, false, false).is_empty());
    }

    #[test]
    fn events_filtered_to_our_ids() {
        let ours = Mutex::new(HashSet::from([7u32]));
        let mine = NotifierEvent::Action { id: 7, key: "default".into() };
        assert_eq!(filter_ours(&ours, mine.clone()), Some(mine));
        assert_eq!(filter_ours(&ours, NotifierEvent::Action { id: 8, key: "x".into() }), None);
        assert_eq!(filter_ours(&ours, NotifierEvent::Closed { id: 7 }), Some(NotifierEvent::Closed { id: 7 }));
        // Closed forgets the id.
        assert_eq!(filter_ours(&ours, NotifierEvent::Reply { id: 7, text: "hi".into() }), None);
    }

    #[test]
    fn markup_is_escaped() {
        assert_eq!(escape_markup("plain text"), "plain text");
        assert_eq!(
            escape_markup(r#"<a href="x">&'</a>"#),
            "&lt;a href=&quot;x&quot;&gt;&amp;&apos;&lt;/a&gt;"
        );
        assert_eq!(escape_markup("&amp;"), "&amp;amp;");
        assert_eq!(escape_markup(""), "");
        assert_eq!(escape_markup("é <b>"), "é &lt;b&gt;");
    }

    #[test]
    fn debug_hides_text() {
        let alert = Alert { summary: "secret otp 123456".into(), body: "body text".into(), ..Alert::default() };
        assert!(!format!("{alert:?}").contains("123456"));
        let ev = NotifierEvent::Reply { id: 1, text: "private reply".into() };
        assert!(!format!("{ev:?}").contains("private"));
    }
}
