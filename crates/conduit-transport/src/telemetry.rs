//! Clipboard, telemetry, media / call control and ring RPCs, plus the live telemetry feed.

use crate::error::TransportError;
use crate::manager::TransportHandle;
use crate::state::ConnectionState;
use conduit_protocol::device::{
    decode_clip_text, encode_action_body, encode_bool_body, encode_clip_text, encode_ring_start,
    CallAction, MediaAction, TelemetryPush, FOCUS_REQUIRED_BODY,
    METHOD_CALL_CONTROL, METHOD_CLIP_GET_IMAGE, METHOD_CLIP_GET_TEXT, METHOD_CLIP_SET_IMAGE,
    METHOD_CLIP_SET_TEXT, METHOD_MEDIA_CONTROL, METHOD_RING_START, METHOD_RING_STOP,
    METHOD_TELEMETRY_GET, METHOD_THEME_GET, METHOD_THEME_SET,
};
use conduit_protocol::rpc::{STATUS_FORBIDDEN, STATUS_OK};
use conduit_protocol::{BatteryState, CallState, ClipImage, ClipKind, MacTheme, MediaState, PhoneTheme, TelemetrySnapshot};
use std::time::Instant;
use tokio::sync::broadcast::error::RecvError;

impl TransportHandle {
    async fn call_clip_get(&self, method: &str) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, Vec::new()).await?;
        match resp.status {
            STATUS_OK => Ok(resp.body),
            STATUS_FORBIDDEN if resp.body == FOCUS_REQUIRED_BODY.as_bytes() => Err(TransportError::FocusRequired),
            status => Err(TransportError::Remote(status)),
        }
    }

    async fn call_status(&self, method: &str, body: Vec<u8>) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, body).await?;
        if resp.status == STATUS_OK {
            Ok(resp.body)
        } else {
            Err(TransportError::Remote(resp.status))
        }
    }

    /// Replaces the phone clipboard with `text` (at most 256 KiB).
    pub async fn clip_set_text(&self, text: &str) -> Result<(), TransportError> {
        let body = encode_clip_text(text)?;
        let digest = self.clip.with_guard(|g| g.record_push(ClipKind::Text, text.as_bytes(), Instant::now()));
        let r = self.call_status(METHOD_CLIP_SET_TEXT, body).await.map(drop);
        if r.is_err() {
            self.clip.with_guard(|g| g.revoke(digest));
        }
        r
    }

    /// Reads the phone clipboard text. [`TransportError::FocusRequired`] when Android blocks it.
    pub async fn clip_get_text(&self) -> Result<String, TransportError> {
        let body = self.call_clip_get(METHOD_CLIP_GET_TEXT).await?;
        Ok(decode_clip_text(&body)?)
    }

    /// Replaces the phone clipboard with a PNG / JPEG / WebP image (at most 8 MiB).
    pub async fn clip_set_image(&self, mime: &str, bytes: Vec<u8>) -> Result<(), TransportError> {
        let img = ClipImage { mime: mime.to_owned(), bytes };
        let body = img.encode()?;
        let digest = self.clip.with_guard(|g| g.record_push(ClipKind::Image, &img.bytes, Instant::now()));
        drop(img);
        let r = self.call_status(METHOD_CLIP_SET_IMAGE, body).await.map(drop);
        if r.is_err() {
            self.clip.with_guard(|g| g.revoke(digest));
        }
        r
    }

    pub async fn clip_get_image(&self) -> Result<ClipImage, TransportError> {
        let body = self.call_clip_get(METHOD_CLIP_GET_IMAGE).await?;
        Ok(ClipImage::decode(&body)?)
    }

    pub async fn telemetry_get(&self, include_artwork: bool) -> Result<TelemetrySnapshot, TransportError> {
        let body = self.call_status(METHOD_TELEMETRY_GET, encode_bool_body(include_artwork)).await?;
        Ok(TelemetrySnapshot::decode(&body)?)
    }

    pub async fn media_control(&self, action: MediaAction) -> Result<(), TransportError> {
        self.call_status(METHOD_MEDIA_CONTROL, encode_action_body(action.code())).await.map(drop)
    }

    pub async fn call_control(&self, action: CallAction) -> Result<(), TransportError> {
        self.call_status(METHOD_CALL_CONTROL, encode_action_body(action.code())).await.map(drop)
    }

    /// Rings the phone at alarm volume; `duration_ms` is clamped to 1 s ..= 30 s.
    pub async fn ring_start(&self, duration_ms: u32) -> Result<(), TransportError> {
        self.call_status(METHOD_RING_START, encode_ring_start(duration_ms)).await.map(drop)
    }

    pub async fn ring_stop(&self) -> Result<(), TransportError> {
        self.call_status(METHOD_RING_STOP, Vec::new()).await.map(drop)
    }

    /// The phone's Material You palette. Older companions answer `404`.
    pub async fn theme_get(&self) -> Result<PhoneTheme, TransportError> {
        let body = self.call_status(METHOD_THEME_GET, Vec::new()).await?;
        Ok(PhoneTheme::decode(&body)?)
    }

    /// Sends the Mac's active palette so the companion UI matches. Older companions answer `404`.
    pub async fn theme_set(&self, theme: &MacTheme) -> Result<(), TransportError> {
        self.call_status(METHOD_THEME_SET, theme.encode()?).await.map(drop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelemetryEvent {
    /// Full state after (re)connect or after lost events.
    Snapshot(TelemetrySnapshot),
    Battery(BatteryState),
    /// Live media change. On a track change this is followed by a second event carrying artwork.
    Media(MediaState),
    Call(CallState),
    Ring { is_ringing: bool },
    /// Phone Material You palette: after every (re)sync and whenever the phone's theme changes.
    Theme(PhoneTheme),
    /// The tunnel left `Active`; previously reported values are stale.
    Offline,
}

/// Keeps a phone telemetry view alive: re-syncs `telemetry.get` on every `Active` transition,
/// forwards live pushes and fetches artwork when the track changes.
pub struct TelemetryFeed;

type TrackKey = (String, String, String, String);

fn key_of(m: &MediaState) -> TrackKey {
    let (a, b, c, d) = m.track_key();
    (a.to_owned(), b.to_owned(), c.to_owned(), d.to_owned())
}

struct Artwork {
    track: Option<TrackKey>,
    jpeg: Option<Vec<u8>>,
}

impl Artwork {
    fn seed(&mut self, m: &MediaState) {
        self.track = m.available.then(|| key_of(m));
        self.jpeg = m.artwork_jpeg.clone();
    }
}

impl TelemetryFeed {
    /// Runs until the transport is gone. `sink` is called on the feed task, in event order.
    pub async fn run<F>(handle: TransportHandle, mut sink: F)
    where
        F: FnMut(TelemetryEvent) + Send,
    {
        let mut state = handle.subscribe_state();
        let mut push = handle.subscribe_push();
        let mut art = Artwork { track: None, jpeg: None };
        let mut was_active = false;
        if *state.borrow_and_update() == ConnectionState::Active {
            was_active = true;
            resync(&handle, &mut art, &mut sink).await;
        }
        loop {
            tokio::select! {
                changed = state.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let now = *state.borrow_and_update();
                    if now == ConnectionState::Active {
                        was_active = true;
                        resync(&handle, &mut art, &mut sink).await;
                    } else if was_active {
                        was_active = false;
                        art = Artwork { track: None, jpeg: None };
                        sink(TelemetryEvent::Offline);
                    }
                }
                msg = push.recv() => match msg {
                    Ok(p) => {
                        // Malformed or unrelated pushes are skipped (never logged: they carry content).
                        let Ok(Some(ev)) = TelemetryPush::from_push(&p) else { continue };
                        match ev {
                            TelemetryPush::Battery(b) => sink(TelemetryEvent::Battery(b)),
                            TelemetryPush::Call(c) => sink(TelemetryEvent::Call(c)),
                            TelemetryPush::Ring { is_ringing } => sink(TelemetryEvent::Ring { is_ringing }),
                            TelemetryPush::Media(m) => on_media(&handle, &mut art, m, &mut sink).await,
                            TelemetryPush::Theme(t) => sink(TelemetryEvent::Theme(t)),
                        }
                    }
                    Err(RecvError::Lagged(_)) => {
                        if handle.state() == ConnectionState::Active {
                            resync(&handle, &mut art, &mut sink).await;
                        }
                    }
                    Err(RecvError::Closed) => return,
                },
            }
        }
    }
}

async fn resync<F: FnMut(TelemetryEvent)>(handle: &TransportHandle, art: &mut Artwork, sink: &mut F) {
    // A failed fetch leaves the previous view; the next Active transition or lag retries.
    if let Ok(snap) = handle.telemetry_get(true).await {
        art.seed(&snap.media);
        sink(TelemetryEvent::Snapshot(snap));
    }
    // Older companions don't know `theme.get` (404): the Mac simply never gets a phone theme.
    if let Ok(theme) = handle.theme_get().await {
        sink(TelemetryEvent::Theme(theme));
    }
}

async fn on_media<F: FnMut(TelemetryEvent)>(
    handle: &TransportHandle,
    art: &mut Artwork,
    mut m: MediaState,
    sink: &mut F,
) {
    if !m.available {
        art.track = None;
        art.jpeg = None;
        sink(TelemetryEvent::Media(m));
        return;
    }
    let key = key_of(&m);
    if art.track.as_ref() == Some(&key) {
        // Same track (play/pause, capabilities): keep the artwork already fetched.
        m.artwork_jpeg = art.jpeg.clone();
        sink(TelemetryEvent::Media(m));
        return;
    }
    art.track = Some(key.clone());
    art.jpeg = None;
    sink(TelemetryEvent::Media(m));
    if let Ok(snap) = handle.telemetry_get(true).await {
        // Only attach if the phone still reports the same track.
        if snap.media.available && key_of(&snap.media) == key {
            art.jpeg = snap.media.artwork_jpeg.clone();
            if art.jpeg.is_some() {
                sink(TelemetryEvent::Media(snap.media));
            }
        }
    }
}
