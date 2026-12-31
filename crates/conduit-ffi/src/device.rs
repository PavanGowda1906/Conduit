//! Clipboard, telemetry, media / call control and Find My Phone exports (Slice 4).
//! Clipboard text and images only pass through memory: never logged, never written to disk.

use crate::{ConduitClient, ConduitError};
use conduit_protocol::device::{CallAction as WireCall, MediaAction as WireMedia};
use conduit_protocol::{
    BatteryState, CallCommand as WireCommand, CallControls, CallRoute as WireRoute, CallState, ChargeSource as WireCharge, MacTheme, MediaState, PhoneTheme, PlayerAction, PlayerState,
    Rating as WireRating, RatingKind as WireRatingKind, TelemetrySnapshot,
};
use conduit_protocol::device::CallPhase as WirePhase;
use conduit_transport::telemetry::{TelemetryEvent, TelemetryFeed};
use conduit_transport::TransportError;
use std::fmt;
use std::sync::Arc;

impl ConduitError {
    pub(crate) fn from_clip(e: TransportError) -> Self {
        match e {
            TransportError::FocusRequired => Self::FocusRequired,
            TransportError::Protocol(p) => Self::InvalidArgument { reason: p.to_string() },
            other => other.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChargeSource {
    None,
    Ac,
    Usb,
    Wireless,
}

impl From<WireCharge> for ChargeSource {
    fn from(s: WireCharge) -> Self {
        match s {
            WireCharge::None => Self::None,
            WireCharge::Ac => Self::Ac,
            WireCharge::Usb => Self::Usb,
            WireCharge::Wireless => Self::Wireless,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct BatteryInfo {
    pub level_pct: u8,
    pub is_charging: bool,
    pub charge_source: ChargeSource,
    pub temp_tenths_c: i16,
}

impl From<BatteryState> for BatteryInfo {
    fn from(b: BatteryState) -> Self {
        Self {
            level_pct: b.level_pct,
            is_charging: b.is_charging,
            charge_source: b.charge_source.into(),
            temp_tenths_c: b.temp_tenths_c,
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct MediaInfo {
    pub available: bool,
    pub package: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub can_next: bool,
    pub can_prev: bool,
    /// JPEG, at most 512 KiB (96 KiB from an older phone); present after a track change once the artwork was fetched.
    pub artwork_jpeg: Option<Vec<u8>>,
}

impl fmt::Debug for MediaInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaInfo").field("available", &self.available).finish_non_exhaustive()
    }
}

impl From<MediaState> for MediaInfo {
    fn from(m: MediaState) -> Self {
        Self {
            available: m.available,
            package: m.package,
            title: m.title,
            artist: m.artist,
            album: m.album,
            is_playing: m.is_playing,
            can_next: m.can_next,
            can_prev: m.can_prev,
            artwork_jpeg: m.artwork_jpeg,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlayerRatingKind {
    None,
    Heart,
    Thumbs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PlayerRating {
    None,
    Up,
    Down,
}

impl From<WireRating> for PlayerRating {
    fn from(r: WireRating) -> Self {
        match r {
            WireRating::None => Self::None,
            WireRating::Up => Self::Up,
            WireRating::Down => Self::Down,
        }
    }
}

impl From<PlayerRating> for WireRating {
    fn from(r: PlayerRating) -> Self {
        match r {
            PlayerRating::None => Self::None,
            PlayerRating::Up => Self::Up,
            PlayerRating::Down => Self::Down,
        }
    }
}

/// A button the playing app adds itself (like, shuffle, repeat, ...).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlayerButtonInfo {
    pub id: String,
    pub label: String,
    /// For `player_icon`; 0 without one.
    pub icon: u32,
}

/// The playing app's own controls. What it does not offer is off, 0 or empty.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlayerInfo {
    pub available: bool,
    pub package: String,
    /// The position moves on by itself.
    pub is_advancing: bool,
    /// At the moment the phone sent this.
    pub position_ms: i64,
    /// -1 when unknown, as for a live stream.
    pub duration_ms: i64,
    pub speed_milli: u32,
    pub can_seek: bool,
    pub can_set_speed: bool,
    pub rating_kind: PlayerRatingKind,
    pub rating: PlayerRating,
    pub volume: u16,
    /// 0 when the volume cannot be set from here.
    pub volume_max: u16,
    pub buttons: Vec<PlayerButtonInfo>,
}

impl fmt::Debug for PlayerButtonInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerButtonInfo").finish_non_exhaustive()
    }
}

impl fmt::Debug for PlayerInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerInfo").field("available", &self.available).finish_non_exhaustive()
    }
}

impl From<PlayerState> for PlayerInfo {
    fn from(p: PlayerState) -> Self {
        Self {
            available: p.available,
            package: p.package,
            is_advancing: p.is_advancing,
            position_ms: p.position_ms,
            duration_ms: p.duration_ms,
            speed_milli: p.speed_milli,
            can_seek: p.can_seek,
            can_set_speed: p.can_set_speed,
            rating_kind: match p.rating_kind {
                WireRatingKind::None => PlayerRatingKind::None,
                WireRatingKind::Heart => PlayerRatingKind::Heart,
                WireRatingKind::Thumbs => PlayerRatingKind::Thumbs,
            },
            rating: p.rating.into(),
            volume: p.volume,
            volume_max: p.volume_max,
            buttons: p
                .buttons
                .into_iter()
                .map(|b| PlayerButtonInfo { id: b.id, label: b.label, icon: b.icon })
                .collect(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PlayerCommandKind {
    Seek { position_ms: i64 },
    /// A `PlayerButtonInfo::id`.
    Button { id: String },
    Rate { rating: PlayerRating },
    Speed { milli: u32 },
    Volume { level: u16 },
}

impl From<PlayerCommandKind> for PlayerAction {
    fn from(c: PlayerCommandKind) -> Self {
        match c {
            PlayerCommandKind::Seek { position_ms } => Self::Seek { position_ms },
            PlayerCommandKind::Button { id } => Self::Button { id },
            PlayerCommandKind::Rate { rating } => Self::Rate(rating.into()),
            PlayerCommandKind::Speed { milli } => Self::Speed { milli },
            PlayerCommandKind::Volume { level } => Self::Volume(level),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CallPhase {
    Idle,
    Ringing,
    OffHook,
}

impl From<WirePhase> for CallPhase {
    fn from(p: WirePhase) -> Self {
        match p {
            WirePhase::Idle => Self::Idle,
            WirePhase::Ringing => Self::Ringing,
            WirePhase::OffHook => Self::OffHook,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CallInfo {
    pub supported: bool,
    pub permission_granted: bool,
    /// The user turned Call Awareness on in the phone app.
    pub enabled: bool,
    pub can_control: bool,
    pub phase: CallPhase,
    pub is_incoming: bool,
    pub since_ms: i64,
}

impl From<CallState> for CallInfo {
    fn from(c: CallState) -> Self {
        Self {
            supported: c.supported,
            permission_granted: c.permission_granted,
            enabled: c.enabled,
            can_control: c.can_control,
            phase: c.phase.into(),
            is_incoming: c.is_incoming,
            since_ms: c.since_ms,
        }
    }
}

/// Where a call is heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CallRoute {
    Earpiece,
    Bluetooth,
    Headset,
    Speaker,
}

impl From<WireRoute> for CallRoute {
    fn from(r: WireRoute) -> Self {
        match r {
            WireRoute::Earpiece => Self::Earpiece,
            WireRoute::Bluetooth => Self::Bluetooth,
            WireRoute::Headset => Self::Headset,
            WireRoute::Speaker => Self::Speaker,
        }
    }
}

impl From<CallRoute> for WireRoute {
    fn from(r: CallRoute) -> Self {
        match r {
            CallRoute::Earpiece => Self::Earpiece,
            CallRoute::Bluetooth => Self::Bluetooth,
            CallRoute::Headset => Self::Headset,
            CallRoute::Speaker => Self::Speaker,
        }
    }
}

/// What this phone lets the computer do with the call that is up, and how the call stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CallControlsInfo {
    pub can_mute: bool,
    pub can_hold: bool,
    pub can_keypad: bool,
    pub can_route: bool,
    /// This Android offers more once the computer has allowed it over adb.
    pub needs_allowing: bool,
    pub is_muted: bool,
    pub is_on_hold: bool,
    pub route: Option<CallRoute>,
    pub routes: Vec<CallRoute>,
}

impl From<CallControls> for CallControlsInfo {
    fn from(c: CallControls) -> Self {
        Self {
            can_mute: c.can_mute,
            can_hold: c.can_hold,
            can_keypad: c.can_keypad,
            can_route: c.can_route,
            needs_allowing: c.needs_allowing,
            is_muted: c.is_muted,
            is_on_hold: c.is_on_hold,
            route: c.route.map(Into::into),
            routes: c.routes.into_iter().map(Into::into).collect(),
        }
    }
}

/// One number of a person in the phone's contacts.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhoneContact {
    pub name: String,
    /// As people write it.
    pub number: String,
    /// "Mobile", "Work" or the user's own word, in the phone's language; may be empty.
    pub kind: String,
    pub is_favourite: bool,
}

/// So that no log line can carry a name or a number.
impl fmt::Debug for PhoneContact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PhoneContact(…)")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct PhoneContacts {
    /// Switched on by the user on the phone, and allowed by Android.
    pub is_allowed: bool,
    pub people: Vec<PhoneContact>,
}

impl From<conduit_protocol::ContactsFound> for PhoneContacts {
    fn from(f: conduit_protocol::ContactsFound) -> Self {
        let one = |c: conduit_protocol::Contact| PhoneContact {
            name: c.name,
            number: c.number,
            kind: c.kind,
            is_favourite: c.is_favourite,
        };
        Self { is_allowed: f.is_allowed, people: f.people.into_iter().map(one).collect() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CallCommand {
    Mute { on: bool },
    Hold { on: bool },
    /// One of `0`-`9`, `*` and `#`.
    Key { key: String },
    Route { to: CallRoute },
}

impl TryFrom<CallCommand> for WireCommand {
    type Error = ConduitError;

    fn try_from(c: CallCommand) -> Result<Self, ConduitError> {
        Ok(match c {
            CallCommand::Mute { on } => Self::Mute(on),
            CallCommand::Hold { on } => Self::Hold(on),
            CallCommand::Key { key } => {
                let mut keys = key.chars();
                match (keys.next(), keys.next()) {
                    (Some(one), None) => Self::Key(one),
                    _ => return Err(ConduitError::InvalidArgument { reason: "one key at a time".into() }),
                }
            }
            CallCommand::Route { to } => Self::Route(to.into()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TelemetryInfo {
    pub battery: BatteryInfo,
    pub media: MediaInfo,
    pub call: CallInfo,
    pub is_ringing_phone: bool,
}

impl From<TelemetrySnapshot> for TelemetryInfo {
    fn from(s: TelemetrySnapshot) -> Self {
        Self {
            battery: s.battery.into(),
            media: s.media.into(),
            call: s.call.into(),
            is_ringing_phone: s.is_ringing_phone,
        }
    }
}

/// The phone's Material You system palette (Android 12+). Each list holds 13 `0x00RRGGBB` tones:
/// 0, 10, 50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 1000. Empty when `available` is false.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PhoneThemeInfo {
    pub available: bool,
    pub accent1: Vec<u32>,
    pub accent2: Vec<u32>,
    pub accent3: Vec<u32>,
    pub neutral1: Vec<u32>,
    pub neutral2: Vec<u32>,
}

impl From<PhoneTheme> for PhoneThemeInfo {
    fn from(t: PhoneTheme) -> Self {
        Self {
            available: t.available,
            accent1: t.accent1,
            accent2: t.accent2,
            accent3: t.accent3,
            neutral1: t.neutral1,
            neutral2: t.neutral2,
        }
    }
}

/// The Mac's active palette for the phone companion UI: 20 `0x00RRGGBB` colors in role order
/// (surface, surfaceContainerLowest … onErrorContainer, seed; see `MAC_THEME_ROLE_NAMES`).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MacThemeInfo {
    pub name: String,
    pub is_dark: bool,
    pub colors: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TelemetryUpdate {
    Snapshot { snapshot: TelemetryInfo },
    Battery { battery: BatteryInfo },
    Media { media: MediaInfo },
    /// The playing app's own controls. Never arrives from a phone without them.
    Player { player: PlayerInfo },
    Call { call: CallInfo },
    /// While a call is up. Never arrives from an older phone app.
    CallControls { controls: CallControlsInfo },
    Ring { is_ringing: bool },
    /// Phone Material You palette (after each sync and on live theme changes).
    Theme { theme: PhoneThemeInfo },
    /// The tunnel dropped; values received so far are stale.
    Offline,
}

impl From<TelemetryEvent> for TelemetryUpdate {
    fn from(e: TelemetryEvent) -> Self {
        match e {
            TelemetryEvent::Snapshot(s) => Self::Snapshot { snapshot: s.into() },
            TelemetryEvent::Battery(b) => Self::Battery { battery: b.into() },
            TelemetryEvent::Media(m) => Self::Media { media: m.into() },
            TelemetryEvent::Player(p) => Self::Player { player: p.into() },
            TelemetryEvent::Call(c) => Self::Call { call: c.into() },
            TelemetryEvent::CallControls(c) => Self::CallControls { controls: c.into() },
            TelemetryEvent::Ring { is_ringing } => Self::Ring { is_ringing },
            TelemetryEvent::Theme(t) => Self::Theme { theme: t.into() },
            TelemetryEvent::Offline => Self::Offline,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MediaAction {
    Play,
    Pause,
    Next,
    Prev,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CallAction {
    Answer,
    End,
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClipImageData {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl fmt::Debug for ClipImageData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClipImageData").field("len", &self.bytes.len()).finish_non_exhaustive()
    }
}

/// Receives telemetry updates in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait TelemetryListener: Send + Sync {
    fn on_update(&self, update: TelemetryUpdate);
}

#[derive(uniffi::Object)]
pub struct TelemetrySubscription {
    task: crate::FeedTask,
}

#[uniffi::export]
impl TelemetrySubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[uniffi::export]
impl ConduitClient {
    /// Streams live phone telemetry; re-syncs a full snapshot on every (re)connect.
    pub fn subscribe_telemetry(&self, listener: Arc<dyn TelemetryListener>) -> Arc<TelemetrySubscription> {
        let feed = TelemetryFeed::run(self.handle().clone(), move |ev| listener.on_update(ev.into()));
        let task = self.spawn_feed(feed);
        Arc::new(TelemetrySubscription { task })
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn get_telemetry(&self, include_artwork: bool) -> Result<TelemetryInfo, ConduitError> {
        Ok(self.handle().telemetry_get(include_artwork).await?.into())
    }

    /// Sends the Mac's palette to the phone companion UI. Older companions answer `Remote(404)`.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn set_mac_theme(&self, theme: MacThemeInfo) -> Result<(), ConduitError> {
        let wire = MacTheme { name: theme.name, is_dark: theme.is_dark, colors: theme.colors };
        self.handle().theme_set(&wire).await.map_err(ConduitError::from_clip)
    }

    /// Sets the phone clipboard text (UTF-8, at most 256 KiB).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn clip_set_text(&self, text: String) -> Result<(), ConduitError> {
        self.handle().clip_set_text(&text).await.map_err(ConduitError::from_clip)
    }

    /// Reads the phone clipboard text; `FocusRequired` when Android blocks background reads.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn clip_get_text(&self) -> Result<String, ConduitError> {
        self.handle().clip_get_text().await.map_err(ConduitError::from_clip)
    }

    /// Sets the phone clipboard image (PNG / JPEG / WebP, at most 8 MiB).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn clip_set_image(&self, mime: String, bytes: Vec<u8>) -> Result<(), ConduitError> {
        self.handle().clip_set_image(&mime, bytes).await.map_err(ConduitError::from_clip)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn clip_get_image(&self) -> Result<ClipImageData, ConduitError> {
        let img = self.handle().clip_get_image().await.map_err(ConduitError::from_clip)?;
        Ok(ClipImageData { mime: img.mime, bytes: img.bytes })
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn media_control(&self, action: MediaAction) -> Result<(), ConduitError> {
        let a = match action {
            MediaAction::Play => WireMedia::Play,
            MediaAction::Pause => WireMedia::Pause,
            MediaAction::Next => WireMedia::Next,
            MediaAction::Prev => WireMedia::Prev,
        };
        Ok(self.handle().media_control(a).await?)
    }

    /// Works the playing app's own controls. `Remote(409)` when another app plays by now.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn player_command(&self, package: String, command: PlayerCommandKind) -> Result<(), ConduitError> {
        Ok(self.handle().player_command(&package, command.into()).await?)
    }

    /// The icon of a button the playing app shows right now: a small PNG, white with alpha.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn player_icon(&self, package: String, icon: u32) -> Result<Vec<u8>, ConduitError> {
        Ok(self.handle().player_icon(&package, icon).await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn call_control(&self, action: CallAction) -> Result<(), ConduitError> {
        let a = match action {
            CallAction::Answer => WireCall::Answer,
            CallAction::End => WireCall::End,
        };
        Ok(self.handle().call_control(a).await?)
    }

    /// Mutes, holds, presses a key or moves the sound of the call that is up. `Remote(409)` when it is over or the
    /// phone can't do that with it.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn call_command(&self, command: CallCommand) -> Result<(), ConduitError> {
        let command = command.try_into()?;
        Ok(self.handle().call_command(command).await?)
    }

    /// The people on the phone whose name or number fits `text`; without text its favourites. For the moment only:
    /// never kept, never logged. `Remote(404)`: the app on the phone is older than this.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn find_contacts(&self, text: String, limit: u8) -> Result<PhoneContacts, ConduitError> {
        Ok(self.handle().find_contacts(&text, limit).await?.into())
    }

    /// Rings the phone at alarm volume for `duration_ms` (clamped to 1 s ..= 30 s).
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn ring_start(&self, duration_ms: u32) -> Result<(), ConduitError> {
        Ok(self.handle().ring_start(duration_ms).await?)
    }

    #[uniffi::method(async_runtime = "tokio")]
    pub async fn ring_stop(&self) -> Result<(), ConduitError> {
        Ok(self.handle().ring_stop().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn exported_types_are_thread_safe() {
        assert_send_sync::<TelemetrySubscription>();
        assert_send_sync::<TelemetryUpdate>();
        assert_send_sync::<TelemetryInfo>();
        assert_send_sync::<ClipImageData>();
    }

    #[test]
    fn clipboard_validates_offline_and_surfaces_not_connected() {
        let c = ConduitClient::new(vec![7; 32], 27777, None, None).expect("client");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("rt");
        rt.block_on(async {
            assert!(matches!(
                c.clip_set_image("image/png".into(), b"nope".to_vec()).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(
                c.clip_set_text("x".repeat(256 * 1024 + 1)).await,
                Err(ConduitError::InvalidArgument { .. })
            ));
            assert!(matches!(c.clip_get_text().await, Err(ConduitError::NotConnected)));
            assert!(matches!(c.ring_stop().await, Err(ConduitError::NotConnected)));
        });
    }

    #[test]
    fn focus_required_maps_to_its_own_error() {
        assert!(matches!(ConduitError::from_clip(TransportError::FocusRequired), ConduitError::FocusRequired));
        assert!(matches!(ConduitError::from_clip(TransportError::NotConnected), ConduitError::NotConnected));
    }
}

// ---- Auto-Sync clipboard (phone -> Mac), Slice 4.5 ----

/// A clipboard change on the phone. Contents live only in memory; `Debug` is redacted.
#[derive(Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ClipboardPushEvent {
    Text { text: String },
    Image { mime: String, bytes: Vec<u8> },
}

impl fmt::Debug for ClipboardPushEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { text } => write!(f, "ClipboardPushEvent::Text(len={})", text.len()),
            Self::Image { mime, bytes } => write!(f, "ClipboardPushEvent::Image(mime={mime}, len={})", bytes.len()),
        }
    }
}

impl From<conduit_transport::ClipboardPushEvent> for ClipboardPushEvent {
    fn from(e: conduit_transport::ClipboardPushEvent) -> Self {
        match e {
            conduit_transport::ClipboardPushEvent::Text(text) => Self::Text { text },
            conduit_transport::ClipboardPushEvent::Image { mime, bytes } => Self::Image { mime, bytes },
        }
    }
}

/// Receives phone clipboard changes in order on a background thread.
#[uniffi::export(with_foreign)]
pub trait ClipboardListener: Send + Sync {
    fn on_clipboard(&self, event: ClipboardPushEvent);
}

#[derive(uniffi::Object)]
pub struct ClipboardSubscription {
    task: crate::FeedTask,
}

#[uniffi::export]
impl ClipboardSubscription {
    pub fn cancel(&self) {
        self.task.abort();
    }
}

#[uniffi::export]
impl ConduitClient {
    /// Turns phone -> Mac clipboard watching on or off. The phone-side watcher only runs while
    /// this is on and the tunnel is `Active`; turning it off stops it immediately.
    pub fn set_clipboard_autosync(&self, enabled: bool) {
        self.handle().set_clipboard_autosync(enabled);
    }

    /// Streams phone clipboard changes (echoes of Mac -> phone writes are already filtered out).
    pub fn subscribe_clipboard(&self, listener: Arc<dyn ClipboardListener>) -> Arc<ClipboardSubscription> {
        let mut rx = self.handle().subscribe_clipboard();
        let fut = async move {
            loop {
                match rx.recv().await {
                    Ok(ev) => listener.on_clipboard(ev.into()),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        };
        let task = self.spawn_feed(fut);
        Arc::new(ClipboardSubscription { task })
    }
}
