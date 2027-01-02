//! Telemetry (battery, media, call, ring, phone theme), clipboard, media/call/ring controls.

use super::types::BridgeError;
use crate::core::{self, on_runtime};
use crate::frb_generated::StreamSink;
use conduit_ffi::{ClipboardListener, TelemetryListener};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeSource {
    None,
    Ac,
    Usb,
    Wireless,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Battery {
    pub level_pct: u8,
    pub is_charging: bool,
    pub charge_source: ChargeSource,
    pub temp_tenths_c: i16,
}

/// Now Playing. `artwork_jpeg` only after a track change once fetched.
#[derive(Clone, PartialEq, Eq)]
pub struct Media {
    pub available: bool,
    pub package: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub artwork_jpeg: Option<Vec<u8>>,
}

impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media").field("available", &self.available).field("is_playing", &self.is_playing).finish_non_exhaustive()
    }
}

/// The playing app's position and what it lets others do with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub available: bool,
    pub package: String,
    /// The position moves on by itself.
    pub is_advancing: bool,
    pub position_ms: i64,
    /// -1 when unknown, as for a live stream.
    pub duration_ms: i64,
    pub can_seek: bool,
}

impl From<conduit_ffi::PlayerInfo> for Player {
    fn from(p: conduit_ffi::PlayerInfo) -> Self {
        Self {
            available: p.available,
            package: p.package,
            is_advancing: p.is_advancing,
            position_ms: p.position_ms,
            duration_ms: p.duration_ms,
            can_seek: p.can_seek,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    Idle,
    Ringing,
    /// In a call.
    OffHook,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub supported: bool,
    pub permission_granted: bool,
    pub enabled: bool,
    pub can_control: bool,
    pub phase: CallPhase,
    pub is_incoming: bool,
    pub since_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneTheme {
    pub available: bool,
    pub accent1: Vec<u32>,
    pub accent2: Vec<u32>,
    pub accent3: Vec<u32>,
    pub neutral1: Vec<u32>,
    pub neutral2: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Telemetry {
    pub battery: Battery,
    pub media: Media,
    pub call: Call,
    pub is_ringing_phone: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryKind {
    Snapshot,
    Battery,
    Media,
    Player,
    Call,
    Ring,
    Theme,
    /// The tunnel dropped; values received so far are stale.
    Offline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetryEvent {
    pub kind: TelemetryKind,
    pub snapshot: Option<Telemetry>,
    pub battery: Option<Battery>,
    pub media: Option<Media>,
    pub player: Option<Player>,
    pub call: Option<Call>,
    pub is_ringing: bool,
    pub theme: Option<PhoneTheme>,
}

fn charge(c: conduit_ffi::ChargeSource) -> ChargeSource {
    use conduit_ffi::ChargeSource as C;
    match c {
        C::None => ChargeSource::None,
        C::Ac => ChargeSource::Ac,
        C::Usb => ChargeSource::Usb,
        C::Wireless => ChargeSource::Wireless,
    }
}

impl From<conduit_ffi::BatteryInfo> for Battery {
    fn from(b: conduit_ffi::BatteryInfo) -> Self {
        Self { level_pct: b.level_pct, is_charging: b.is_charging, charge_source: charge(b.charge_source), temp_tenths_c: b.temp_tenths_c }
    }
}

impl From<conduit_ffi::MediaInfo> for Media {
    fn from(m: conduit_ffi::MediaInfo) -> Self {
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

impl From<conduit_ffi::CallInfo> for Call {
    fn from(c: conduit_ffi::CallInfo) -> Self {
        use conduit_ffi::CallPhase as P;
        Self {
            supported: c.supported,
            permission_granted: c.permission_granted,
            enabled: c.enabled,
            can_control: c.can_control,
            phase: match c.phase {
                P::Idle => CallPhase::Idle,
                P::Ringing => CallPhase::Ringing,
                P::OffHook => CallPhase::OffHook,
            },
            is_incoming: c.is_incoming,
            since_ms: c.since_ms,
        }
    }
}

impl From<conduit_ffi::PhoneThemeInfo> for PhoneTheme {
    fn from(t: conduit_ffi::PhoneThemeInfo) -> Self {
        Self { available: t.available, accent1: t.accent1, accent2: t.accent2, accent3: t.accent3, neutral1: t.neutral1, neutral2: t.neutral2 }
    }
}

impl From<conduit_ffi::TelemetryInfo> for Telemetry {
    fn from(t: conduit_ffi::TelemetryInfo) -> Self {
        Self { battery: t.battery.into(), media: t.media.into(), call: t.call.into(), is_ringing_phone: t.is_ringing_phone }
    }
}

impl TelemetryEvent {
    fn base(kind: TelemetryKind) -> Self {
        Self { kind, snapshot: None, battery: None, media: None, player: None, call: None, is_ringing: false, theme: None }
    }
}

impl TelemetryEvent {
    /// `None` for what this app does not show yet.
    fn from_update(u: conduit_ffi::TelemetryUpdate) -> Option<Self> {
        use conduit_ffi::TelemetryUpdate as U;
        Some(match u {
            U::Snapshot { snapshot } => Self { snapshot: Some(snapshot.into()), ..Self::base(TelemetryKind::Snapshot) },
            U::Battery { battery } => Self { battery: Some(battery.into()), ..Self::base(TelemetryKind::Battery) },
            U::Media { media } => Self { media: Some(media.into()), ..Self::base(TelemetryKind::Media) },
            U::Player { player } => Self { player: Some(player.into()), ..Self::base(TelemetryKind::Player) },
            U::Call { call } => Self { call: Some(call.into()), ..Self::base(TelemetryKind::Call) },
            U::Ring { is_ringing } => Self { is_ringing, ..Self::base(TelemetryKind::Ring) },
            U::Theme { theme } => Self { theme: Some(theme.into()), ..Self::base(TelemetryKind::Theme) },
            U::Offline => Self::base(TelemetryKind::Offline),
            U::CallControls { .. } => return None,
        })
    }
}

struct TelemetryForwarder(StreamSink<TelemetryEvent>);

impl TelemetryListener for TelemetryForwarder {
    fn on_update(&self, update: conduit_ffi::TelemetryUpdate) {
        if let Some(event) = TelemetryEvent::from_update(update) {
            let _ = self.0.add(event);
        }
    }
}

pub fn watch_telemetry(sink: StreamSink<TelemetryEvent>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_telemetry(Arc::new(TelemetryForwarder(sink)));
    core::lock()?.replace_sub("telemetry", sub);
    Ok(())
}

pub async fn get_telemetry(include_artwork: bool) -> Result<Telemetry, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.get_telemetry(include_artwork).await }).await.map(Telemetry::from)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    Play,
    Pause,
    Next,
    Prev,
}

pub async fn media_control(command: MediaCommand) -> Result<(), BridgeError> {
    let c = core::client()?;
    let action = match command {
        MediaCommand::Play => conduit_ffi::MediaAction::Play,
        MediaCommand::Pause => conduit_ffi::MediaAction::Pause,
        MediaCommand::Next => conduit_ffi::MediaAction::Next,
        MediaCommand::Prev => conduit_ffi::MediaAction::Prev,
    };
    on_runtime(async move { c.media_control(action).await }).await
}

/// Moves the playing app `package` to a position. A conflict when another app plays by now.
pub async fn player_seek(package: String, position_ms: i64) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.player_command(package, conduit_ffi::PlayerCommandKind::Seek { position_ms }).await }).await
}

pub async fn call_control(answer: bool) -> Result<(), BridgeError> {
    let c = core::client()?;
    let action = if answer { conduit_ffi::CallAction::Answer } else { conduit_ffi::CallAction::End };
    on_runtime(async move { c.call_control(action).await }).await
}

pub async fn ring_start(duration_ms: u32) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.ring_start(duration_ms).await }).await
}

pub async fn ring_stop() -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.ring_stop().await }).await
}

/// The computer's theme, so the phone app can "Match Mac" (here: match PC).
pub async fn set_pc_theme(name: String, is_dark: bool, colors: Vec<u32>) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.set_mac_theme(conduit_ffi::MacThemeInfo { name, is_dark, colors }).await }).await
}

// --- Clipboard -----------------------------------------------------------------------------

pub async fn clip_set_text(text: String) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.clip_set_text(text).await }).await
}

pub async fn clip_get_text() -> Result<String, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.clip_get_text().await }).await
}

pub async fn clip_set_image(mime: String, bytes: Vec<u8>) -> Result<(), BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.clip_set_image(mime, bytes).await }).await
}

#[derive(Clone, PartialEq, Eq)]
pub struct ClipImage {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for ClipImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipImage").field("mime", &self.mime).field("len", &self.bytes.len()).finish()
    }
}

pub async fn clip_get_image() -> Result<ClipImage, BridgeError> {
    let c = core::client()?;
    on_runtime(async move { c.clip_get_image().await }).await.map(|i| ClipImage { mime: i.mime, bytes: i.bytes })
}

/// Phone -> PC clipboard push (auto-sync). `text` or `image_*` is set.
#[derive(Clone, PartialEq, Eq)]
pub struct ClipPush {
    pub text: Option<String>,
    pub image_mime: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
}

impl std::fmt::Debug for ClipPush {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipPush").field("is_text", &self.text.is_some()).finish_non_exhaustive()
    }
}

struct ClipForwarder(StreamSink<ClipPush>);

impl ClipboardListener for ClipForwarder {
    fn on_clipboard(&self, event: conduit_ffi::ClipboardPushEvent) {
        let push = match event {
            conduit_ffi::ClipboardPushEvent::Text { text } => ClipPush { text: Some(text), image_mime: None, image_bytes: None },
            conduit_ffi::ClipboardPushEvent::Image { mime, bytes } => {
                ClipPush { text: None, image_mime: Some(mime), image_bytes: Some(bytes) }
            }
        };
        let _ = self.0.add(push);
    }
}

pub fn set_clipboard_autosync(enabled: bool) -> Result<(), BridgeError> {
    core::client()?.set_clipboard_autosync(enabled);
    Ok(())
}

pub fn watch_clipboard(sink: StreamSink<ClipPush>) -> Result<(), BridgeError> {
    let c = core::client()?;
    let sub = c.subscribe_clipboard(Arc::new(ClipForwarder(sink)));
    core::lock()?.replace_sub("clipboard", sub);
    Ok(())
}
