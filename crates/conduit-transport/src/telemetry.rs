//! Clipboard, telemetry, media / call control and ring RPCs, plus the live telemetry feed.

use crate::error::TransportError;
use crate::manager::TransportHandle;
use crate::session_feed::{run_session_feed, SessionDown, SessionFeed};
use conduit_protocol::Push;
use crate::state::ConnectionState;
use conduit_protocol::calls::{METHOD_CALL_COMMAND, METHOD_CALL_CONTROLS};
use conduit_protocol::contacts::{ContactsFound, ContactsQuery, METHOD_CONTACTS_FIND};
use conduit_protocol::device::{
    decode_clip_text, encode_action_body, encode_bool_body, encode_clip_text, encode_ring_start,
    CallAction, CallPhase, MediaAction, TelemetryPush, FOCUS_REQUIRED_BODY,
    METHOD_CALL_CONTROL, METHOD_CLIP_GET_IMAGE, METHOD_CLIP_GET_TEXT, METHOD_CLIP_SET_IMAGE,
    METHOD_CLIP_SET_TEXT, METHOD_MEDIA_CONTROL, METHOD_RING_START, METHOD_RING_STOP,
    METHOD_TELEMETRY_GET, METHOD_THEME_GET, METHOD_THEME_SET,
};
use conduit_protocol::player::{
    decode_player_icon, encode_player_artwork_request, encode_player_icon_request, METHOD_PLAYER_ARTWORK,
    METHOD_PLAYER_COMMAND, METHOD_PLAYER_GET, METHOD_PLAYER_ICON, PLAYER_ARTWORK_EDGE,
};
use conduit_protocol::rpc::{STATUS_FORBIDDEN, STATUS_NOT_FOUND, STATUS_OK};
use conduit_protocol::{
    BatteryState, CallCommand, CallControls, CallState, ClipImage, ClipKind, MacTheme, MediaState, PhoneTheme, PlayerAction, PlayerArtwork,
    PlayerCommand, PlayerState, TelemetrySnapshot,
};
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

/// First wait after a picture could not be fetched; it doubles with every try.
const ARTWORK_RETRY: Duration = Duration::from_secs(2);
const ARTWORK_TRIES: u32 = 5;

impl TransportHandle {
    async fn call_clip_get(&self, method: &str) -> Result<Vec<u8>, TransportError> {
        let resp = self.call(method, Vec::new()).await?;
        match resp.status {
            STATUS_OK => Ok(resp.body),
            STATUS_FORBIDDEN if resp.body == FOCUS_REQUIRED_BODY.as_bytes() => Err(TransportError::FocusRequired),
            status => Err(TransportError::Remote(status)),
        }
    }

    /// Replaces the phone clipboard with `text` (at most 256 KiB).
    pub async fn clip_set_text(&self, text: &str) -> Result<(), TransportError> {
        let body = encode_clip_text(text)?;
        let digest = self.clip.with_guard(|g| g.record_push(ClipKind::Text, text.as_bytes(), Instant::now()));
        let r = self.call_ok(METHOD_CLIP_SET_TEXT, body).await.map(drop);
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
        let r = self.call_ok(METHOD_CLIP_SET_IMAGE, body).await.map(drop);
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
        let body = self.call_ok(METHOD_TELEMETRY_GET, encode_bool_body(include_artwork)).await?;
        Ok(TelemetrySnapshot::decode(&body)?)
    }

    pub async fn media_control(&self, action: MediaAction) -> Result<(), TransportError> {
        self.call_ok(METHOD_MEDIA_CONTROL, encode_action_body(action.code())).await.map(drop)
    }

    pub async fn player_get(&self) -> Result<PlayerState, TransportError> {
        let body = self.call_ok(METHOD_PLAYER_GET, Vec::new()).await?;
        Ok(PlayerState::decode(&body)?)
    }

    /// `Remote(409)` when another app plays by now, or it no longer offers this.
    pub async fn player_command(&self, package: &str, action: PlayerAction) -> Result<(), TransportError> {
        let body = PlayerCommand { package: package.to_owned(), action }.encode()?;
        self.call_ok(METHOD_PLAYER_COMMAND, body).await.map(drop)
    }

    /// The icon of a button the playing app shows right now: a small PNG, white with alpha.
    pub async fn player_icon(&self, package: &str, icon: u32) -> Result<Vec<u8>, TransportError> {
        let body = self.call_ok(METHOD_PLAYER_ICON, encode_player_icon_request(package, icon)?).await?;
        Ok(decode_player_icon(&body)?)
    }

    async fn player_artwork(&self) -> Result<PlayerArtwork, TransportError> {
        let body = encode_player_artwork_request(PLAYER_ARTWORK_EDGE);
        Ok(PlayerArtwork::decode(&self.call_ok(METHOD_PLAYER_ARTWORK, body).await?)?)
    }

    pub async fn call_control(&self, action: CallAction) -> Result<(), TransportError> {
        self.call_ok(METHOD_CALL_CONTROL, encode_action_body(action.code())).await.map(drop)
    }

    /// What the phone lets the computer do with the call that is up. Older companions answer `404`.
    pub async fn call_controls(&self) -> Result<CallControls, TransportError> {
        Ok(CallControls::decode(&self.call_ok(METHOD_CALL_CONTROLS, Vec::new()).await?)?)
    }

    /// `Remote(409)` when the call is over, or the phone can't do this with it.
    pub async fn call_command(&self, command: CallCommand) -> Result<(), TransportError> {
        self.call_ok(METHOD_CALL_COMMAND, command.encode()?).await.map(drop)
    }

    /// The people on the phone whose name or number fits `text`; without text its favourites. Older companions answer `404`.
    pub async fn find_contacts(&self, text: &str, limit: u8) -> Result<ContactsFound, TransportError> {
        let body = ContactsQuery::new(text, limit).encode()?;
        Ok(ContactsFound::decode(&self.call_ok(METHOD_CONTACTS_FIND, body).await?)?)
    }

    /// Rings the phone at alarm volume; `duration_ms` is clamped to 1 s ..= 30 s.
    pub async fn ring_start(&self, duration_ms: u32) -> Result<(), TransportError> {
        self.call_ok(METHOD_RING_START, encode_ring_start(duration_ms)).await.map(drop)
    }

    pub async fn ring_stop(&self) -> Result<(), TransportError> {
        self.call_ok(METHOD_RING_STOP, Vec::new()).await.map(drop)
    }

    /// The phone's Material You palette. Older companions answer `404`.
    pub async fn theme_get(&self) -> Result<PhoneTheme, TransportError> {
        let body = self.call_ok(METHOD_THEME_GET, Vec::new()).await?;
        Ok(PhoneTheme::decode(&body)?)
    }

    /// Sends the Mac's active palette so the companion UI matches. Older companions answer `404`.
    pub async fn theme_set(&self, theme: &MacTheme) -> Result<(), TransportError> {
        self.call_ok(METHOD_THEME_SET, theme.encode()?).await.map(drop)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelemetryEvent {
    /// Full state after (re)connect or after lost events.
    Snapshot(TelemetrySnapshot),
    Battery(BatteryState),
    /// Live media change. On a track change this is followed by a second event carrying artwork.
    Media(MediaState),
    /// The playing app's own controls. Never arrives from a phone without them.
    Player(PlayerState),
    Call(CallState),
    /// While a call is up. Never arrives from an older phone app.
    CallControls(CallControls),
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

type ArtworkFetch = Pin<Box<dyn Future<Output = Result<PlayerArtwork, TransportError>> + Send>>;

/// The picture of the current track.
#[derive(Default)]
struct Artwork {
    track: Option<TrackKey>,
    /// What was sent with `track`.
    jpeg: Option<Vec<u8>>,

    // Only with a phone that has `player.*`: pictures come by id, large, and never through
    // `telemetry.get`.
    by_id: bool,
    /// The picture `track` should have, and the app it is from.
    wanted: Option<(String, u32)>,
    /// The last one fetched. The next track of an album usually has the same one.
    held: Option<PlayerArtwork>,
    fetch: Option<ArtworkFetch>,
    tries: u32,
    retry_at: Option<tokio::time::Instant>,
}

impl Artwork {
    fn seed(&mut self, m: &MediaState) {
        let track = m.available.then(|| key_of(m));
        if self.track != track {
            self.want(None);
        }
        self.track = track;
        self.jpeg = m.artwork_jpeg.clone();
    }

    fn want(&mut self, wanted: Option<(String, u32)>) {
        if self.wanted != wanted {
            self.wanted = wanted;
            self.fetch = None;
            self.tries = 0;
            self.retry_at = None;
        }
    }

    /// The wanted picture, if it is here.
    fn found(&self) -> Option<&PlayerArtwork> {
        let (_, id) = self.wanted.as_ref()?;
        self.held.as_ref().filter(|a| a.id == *id)
    }
}

impl TelemetryFeed {
    /// Runs until the transport is gone. `sink` is called on the feed task, in event order.
    pub async fn run<F>(handle: TransportHandle, sink: F)
    where
        F: FnMut(TelemetryEvent) + Send,
    {
        run_session_feed(handle, Telemetry { sink, art: Artwork::default(), media: None }).await;
    }
}

struct Telemetry<F> {
    sink: F,
    art: Artwork,
    /// What plays, as last reported: a picture that arrives later goes out with it.
    media: Option<MediaState>,
}

impl<F: FnMut(TelemetryEvent) + Send> SessionFeed for Telemetry<F> {
    async fn up(&mut self, handle: &TransportHandle) {
        self.resync(handle).await;
    }

    /// A replaced session is followed by `up`, which re-syncs without going offline.
    fn down(&mut self, _handle: &TransportHandle, why: SessionDown) {
        if why == SessionDown::Left {
            self.art = Artwork::default();
            self.media = None;
            (self.sink)(TelemetryEvent::Offline);
        } else {
            // The question went to the old session. `up` asks again.
            self.art.want(None);
        }
    }

    async fn push(&mut self, handle: &TransportHandle, p: &Push) {
        // Malformed or unrelated pushes are skipped (never logged: they carry content).
        let Ok(Some(ev)) = TelemetryPush::from_push(p) else { return };
        match ev {
            TelemetryPush::Battery(b) => (self.sink)(TelemetryEvent::Battery(b)),
            TelemetryPush::Call(c) => (self.sink)(TelemetryEvent::Call(c)),
            TelemetryPush::CallControls(c) => (self.sink)(TelemetryEvent::CallControls(c)),
            TelemetryPush::Ring { is_ringing } => (self.sink)(TelemetryEvent::Ring { is_ringing }),
            TelemetryPush::Media(m) => self.on_media(handle, m).await,
            TelemetryPush::Player(s) => self.on_player(handle, s),
            TelemetryPush::Theme(t) => (self.sink)(TelemetryEvent::Theme(t)),
        }
    }

    fn deadline(&self) -> Option<tokio::time::Instant> {
        self.art.retry_at
    }

    async fn on_deadline(&mut self, handle: &TransportHandle) {
        self.fetch_picture(handle);
    }

    async fn work(&mut self) {
        let Some(fetch) = self.art.fetch.as_mut() else { return std::future::pending().await };
        let answer = fetch.await;
        self.art.fetch = None;
        match answer {
            Ok(a) => self.art.held = Some(a),
            // No picture that could be sent: the same question gets the same answer.
            Err(TransportError::Remote(STATUS_NOT_FOUND)) => return,
            Err(_) => {}
        }
        self.attach_picture();
        // It failed, or the phone has moved on to another picture and its push is on the way.
        if self.art.found().is_none() && self.art.tries < ARTWORK_TRIES {
            self.art.retry_at = Some(tokio::time::Instant::now() + ARTWORK_RETRY * 2u32.pow(self.art.tries - 1));
        }
    }

    /// Lost updates: fetch the whole state again.
    async fn lagged(&mut self, handle: &TransportHandle) {
        if handle.state() == ConnectionState::Active {
            self.resync(handle).await;
        }
    }
}

impl<F: FnMut(TelemetryEvent) + Send> Telemetry<F> {
    fn send_media(&mut self, m: MediaState) {
        self.media = Some(m.clone());
        (self.sink)(TelemetryEvent::Media(m));
    }

    async fn resync(&mut self, handle: &TransportHandle) {
        // `sys.hello` says whether the phone has `player.*`. A feed can start before that answer is
        // in; then the only way to know is to ask (an older phone answers 404).
        self.art.by_id = match handle.peer_info() {
            Some(info) => info.features.is_some_and(|f| f.supports_player()),
            None => handle.player_get().await.is_ok(),
        };
        // A failed fetch leaves the previous view; the next Active transition or lag retries.
        if let Ok(mut snap) = handle.telemetry_get(!self.art.by_id).await {
            if self.art.by_id && self.art.track.is_some() && self.art.track == Some(key_of(&snap.media)) {
                snap.media.artwork_jpeg = self.art.jpeg.clone();
            }
            self.art.seed(&snap.media);
            self.media = Some(snap.media.clone());
            let is_calling = snap.call.phase != CallPhase::Idle;
            (self.sink)(TelemetryEvent::Snapshot(snap));
            // In the middle of a call. Its changes come by themselves.
            if is_calling {
                if let Ok(c) = handle.call_controls().await {
                    (self.sink)(TelemetryEvent::CallControls(c));
                }
            }
        }
        if self.art.by_id {
            // After the track, like the pushes: the picture belongs to what was sent last.
            if let Ok(p) = handle.player_get().await {
                self.on_player(handle, p);
            }
        }
        // Older companions don't know `theme.get` (404): the Mac simply never gets a phone theme.
        if let Ok(theme) = handle.theme_get().await {
            (self.sink)(TelemetryEvent::Theme(theme));
        }
    }

    fn on_player(&mut self, handle: &TransportHandle, p: PlayerState) {
        self.art.by_id = true;
        self.art.want((p.available && p.artwork_id != 0).then(|| (p.package.clone(), p.artwork_id)));
        (self.sink)(TelemetryEvent::Player(p));
        self.attach_picture();
        // Once per picture; `work` decides about another try.
        if self.art.wanted.is_some() && self.art.found().is_none() && self.art.tries == 0 {
            self.fetch_picture(handle);
        }
    }

    fn fetch_picture(&mut self, handle: &TransportHandle) {
        self.art.tries += 1;
        self.art.retry_at = None;
        let handle = handle.clone();
        self.art.fetch = Some(Box::pin(async move { handle.player_artwork().await }));
    }

    /// Sends the track again with its picture, once that is here.
    fn attach_picture(&mut self) {
        let Some(jpeg) = self.art.found().map(|a| a.jpeg.clone()) else { return };
        let Some((package, _)) = &self.art.wanted else { return };
        let Some(mut m) = self.media.clone().filter(|m| m.available && m.package == *package) else { return };
        if self.art.jpeg.as_ref() != Some(&jpeg) {
            self.art.jpeg = Some(jpeg.clone());
            m.artwork_jpeg = Some(jpeg);
            self.send_media(m);
        }
    }

    async fn on_media(&mut self, handle: &TransportHandle, mut m: MediaState) {
        if !m.available {
            self.art.track = None;
            self.art.jpeg = None;
            self.art.want(None);
            self.send_media(m);
            return;
        }
        let key = key_of(&m);
        if self.art.track.as_ref() == Some(&key) {
            // Same track (play/pause, capabilities): keep the artwork already fetched.
            m.artwork_jpeg = self.art.jpeg.clone();
            self.send_media(m);
            return;
        }
        self.art.track = Some(key.clone());
        self.art.jpeg = None;
        self.art.want(None);
        self.send_media(m);
        if self.art.by_id {
            // `telemetry.player` follows and says which picture belongs to the track.
            return;
        }
        if let Ok(snap) = handle.telemetry_get(true).await {
            // Only attach if the phone still reports the same track.
            if snap.media.available && key_of(&snap.media) == key {
                self.art.jpeg = snap.media.artwork_jpeg.clone();
                if self.art.jpeg.is_some() {
                    self.send_media(snap.media);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(title: &str) -> MediaState {
        MediaState { available: true, package: "com.music".into(), title: title.into(), ..Default::default() }
    }

    #[tokio::test]
    async fn only_a_picture_that_may_come_later_is_asked_for_again() {
        for (error, again) in [(TransportError::Remote(404), false), (TransportError::Remote(503), true)] {
            let mut feed = Telemetry { sink: |_| {}, art: Artwork::default(), media: None };
            feed.art.want(Some(("com.music".into(), 1)));
            feed.art.tries = 1;
            feed.art.fetch = Some(Box::pin(async move { Err(error) }));
            feed.work().await;
            assert_eq!(feed.deadline().is_some(), again);
        }
    }

    /// The updates that said so were lost, and asking for the new picture may fail.
    #[test]
    fn a_track_that_changed_unseen_does_not_get_the_old_picture() {
        let mut art = Artwork { by_id: true, ..Default::default() };
        art.seed(&media("A"));
        art.want(Some(("com.music".into(), 1)));
        art.held = Some(PlayerArtwork { id: 1, jpeg: vec![0xFF] });
        art.seed(&media("A"));
        assert!(art.found().is_some(), "the same track keeps its picture");
        art.seed(&media("B"));
        assert!(art.found().is_none());
    }
}
