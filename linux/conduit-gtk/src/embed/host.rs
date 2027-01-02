//! What a [`Session`](super::Session) needs from the app: routes to the phone, a decoder, a speaker and
//! the clipboard rules. Tests and the demo put other hosts in its place.

use super::session::Session;
use crate::ui::Ctx;
use crate::video;
use conduit_adb::{Adb, Serial};
use conduit_mirror::SessionOptions;
use gtk::gdk;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use zeroize::Zeroizing;

/// One way to the active phone.
#[derive(Clone)]
pub struct Route {
    pub adb: Adb,
    pub serial: Serial,
}

pub type OnVideo = Rc<dyn Fn(video::Event)>;
pub type PushVideo = Box<dyn Fn(video::AccessUnit) + Send + Sync>;
pub type SpeakerFactory = Arc<dyn Fn(video::audio::Format) -> Result<Box<dyn Speaker>, String> + Send + Sync>;

/// The decoder and its picture.
pub trait View {
    /// A new stream; `keep` leaves the last picture up until its first one.
    fn begin(&self, codec: video::Codec, keep: bool);
    fn input(&self) -> PushVideo;
    fn paintable(&self) -> Option<gdk::Paintable>;
    fn format(&self) -> Option<video::VideoFormat>;
    fn snapshot(&self) -> Option<gdk::Texture>;
    fn stats(&self) -> video::Stats;
}

impl View for video::Pipeline {
    fn begin(&self, codec: video::Codec, keep: bool) {
        self.reset(codec, keep);
    }

    fn input(&self) -> PushVideo {
        let input = video::Pipeline::input(self);
        Box::new(move |u| input.push(u))
    }

    fn paintable(&self) -> Option<gdk::Paintable> {
        Some(video::Pipeline::paintable(self))
    }

    fn format(&self) -> Option<video::VideoFormat> {
        video::Pipeline::format(self)
    }

    fn snapshot(&self) -> Option<gdk::Texture> {
        video::Pipeline::snapshot(self)
    }

    fn stats(&self) -> video::Stats {
        video::Pipeline::stats(self)
    }
}

/// A running sound output. Used from the engine's audio thread and the main thread.
pub trait Speaker: Send {
    fn push(&self, data: Vec<u8>);
    fn set_muted(&self, muted: bool);
    fn set_volume(&self, volume: f64);
    fn failed(&self) -> bool;
}

pub(crate) struct PlayerSpeaker(pub video::audio::Player, pub video::audio::Input);

impl Speaker for PlayerSpeaker {
    fn push(&self, data: Vec<u8>) {
        self.1.push(data);
    }

    fn set_muted(&self, muted: bool) {
        self.0.set_muted(muted);
    }

    fn set_volume(&self, volume: f64) {
        self.0.set_volume(volume);
    }

    fn failed(&self) -> bool {
        self.0.failed()
    }
}

/// How the clipboard is shared right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClipboardRules {
    /// The user's Auto-Sync setting.
    pub autosync: bool,
    /// Conduit's own encrypted link is up and carries clipboard changes both ways.
    pub linked: bool,
}

impl ClipboardRules {
    /// The engine reports the phone's clipboard only when nobody else does and the user wants it.
    pub fn engine_sync(self) -> bool {
        self.autosync && !self.linked
    }
}

/// What a paste or drop brings to the phone.
pub enum Handed {
    /// The bytes of a picture file.
    Picture(Vec<u8>),
    Files(Vec<PathBuf>),
}

pub trait Host {
    fn runtime(&self) -> tokio::runtime::Handle;
    /// The installed scrcpy program.
    fn scrcpy(&self) -> Option<PathBuf>;
    /// Ways to the active phone, best first. Empty: no phone.
    fn routes(&self) -> Vec<Route>;
    /// Why nothing can start, ready to show.
    fn blocker(&self) -> Option<String>;

    fn view(&self, codec: video::Codec, on_event: OnVideo) -> Rc<dyn View> {
        Rc::new(video::Pipeline::new(codec, video::Options::from_env(), move |e| on_event(e)))
    }

    fn speaker(&self) -> SpeakerFactory {
        Arc::new(|format| {
            let player = video::audio::Player::new(format)?;
            let input = player.input();
            Ok(Box::new(PlayerSpeaker(player, input)) as Box<dyn Speaker>)
        })
    }

    fn clipboard(&self) -> ClipboardRules {
        ClipboardRules::default()
    }

    /// The phone's sound has a stream of its own: a picture beside it starts without, or everything is heard
    /// twice.
    fn sound_has_a_stream(&self) -> bool {
        false
    }

    /// Last changes to the options before a start.
    fn prepare(&self, mut o: SessionOptions) -> SessionOptions {
        o.clipboard_sync = self.clipboard().engine_sync();
        o.true_mouse = self.true_mouse(matches!(o.source, conduit_mirror::VideoSource::NewDisplay(_)));
        o.software_encoder = self.software_encoder();
        if o.is_camera() {
            // The server ends a camera's session on anything meant for a screen.
            (o.clipboard_sync, o.true_mouse) = (false, false);
        }
        o
    }

    /// The phone's clipboard changed (only while [`ClipboardRules::engine_sync`] held at the start).
    fn phone_clipboard(&self, _text: Zeroizing<String>) {}
    /// `text` goes to the phone's clipboard through the engine: its echo must not come back.
    fn sent_to_phone(&self, _text: &str) {}
    /// Pasted or dropped on a session's picture, for the app that is open there. `at`: where on it, 0 to 1.
    fn hand_over(&self, _what: Handed, _on: &Session, _at: Option<(f64, f64)>) {}
    /// A short message for the user, without phone content.
    fn notice(&self, _text: &str) {}
    /// The phone takes no clicks and keys from the session.
    fn input_refused(&self) {}
    /// A session started, ended or changed its route.
    fn activity_changed(&self) {}

    /// The phone's Android API level, when it is known.
    fn phone_sdk(&self) -> Option<u32> {
        None
    }
    /// Whether an app starts game mode by itself: the user's answer, `None` before there is one.
    fn game_choice(&self, _package: &str) -> Option<bool> {
        None
    }
    fn set_game_choice(&self, _package: &str, _choice: Option<bool>) {}
    /// Game mode uses the mouse's own movement, without the desktop's acceleration.
    fn game_raw(&self) -> bool {
        true
    }
    /// Controllers of this computer also work on the phone.
    fn passes_gamepads(&self) -> bool {
        true
    }
    /// Android's own encoder, when the video chip of the phone in use is known not to work.
    fn software_encoder(&self) -> Option<String> {
        None
    }
    fn set_software_encoder(&self, _name: Option<&str>) {}
    /// The next session runs Conduit's mouse helper on the phone, for PC Mode's desktop or for the phone's
    /// own screen.
    fn true_mouse(&self, _desktop: bool) -> bool {
        false
    }
}

/// `Settings.extra` key: `{"<peer id>": {"name": "<encoder>", "since": <seconds>}}`.
const ENCODER_KEY: &str = "softwareEncoder";
/// A system update may repair the video chip, so it gets another try after a month.
const ENCODER_LIFETIME: u64 = 30 * 86_400;

fn known_encoder(extra: &Json, phone: &str, now: u64) -> Option<String> {
    let e = extra.get(ENCODER_KEY)?.get(phone)?;
    let since = e.get("since")?.as_u64()?;
    let name = e.get("name")?.as_str().filter(|n| conduit_mirror::is_valid_encoder(n))?;
    now.checked_sub(since).filter(|age| *age < ENCODER_LIFETIME).map(|_| name.to_owned())
}

fn remember_encoder(extra: &mut Json, phone: &str, name: Option<&str>, now: u64) {
    let Some(phones) = object(extra, ENCODER_KEY) else { return };
    match name {
        Some(n) => phones.insert(phone.to_owned(), serde_json::json!({"name": n, "since": now})),
        None => phones.remove(phone),
    };
}

fn unix_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `Settings.extra` key of game mode: `{"apps": {"<package>": bool}, "raw": bool}`.
const GAME_KEY: &str = "gameMode";
/// `Settings.extra` key of "Game Controllers".
const GAMEPADS_KEY: &str = "conduit.mirror.gamepads";

/// On before the user said anything, as on the Mac.
pub(crate) fn passes_gamepads(settings: &Json) -> bool {
    settings.get(GAMEPADS_KEY).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// On leaves nothing behind: the row in Settings takes itself for on when switching it on changes nothing.
pub(crate) fn set_passes_gamepads(settings: &mut Json, on: bool) {
    if on {
        settings.remove(GAMEPADS_KEY);
    } else {
        settings.insert(GAMEPADS_KEY.into(), false.into());
    }
}

/// Whether PC Mode uses the mouse helper before the user said anything. The phone's own screen never does.
const TRUE_MOUSE_IN_PC_MODE: bool = false;

/// As a desktop notification: Conduit's own window may be closed, and it is too long for a toast.
pub(crate) fn tell_input_refused(ctx: &Ctx) {
    let (title, text) = conduit_scrcpy::output::INPUT_REFUSED;
    ctx.toasts.note(title, text);
}

fn true_mouse_key(desktop: bool) -> &'static str {
    if desktop {
        "trueMouseDesktop"
    } else {
        "trueMousePhone"
    }
}

/// The setting "True mouse". It holds from the next start of a picture on.
pub(crate) fn true_mouse(settings: &Json, desktop: bool) -> bool {
    let set = settings.get(true_mouse_key(desktop)).and_then(|v| v.as_bool());
    conduit_mirror::true_mouse::is_built_in() && set.unwrap_or(desktop && TRUE_MOUSE_IN_PC_MODE)
}

pub(crate) fn set_true_mouse(ctx: &Ctx, desktop: bool, on: bool) {
    ctx.update_settings(|s| {
        s.extra.insert(true_mouse_key(desktop).into(), on.into());
    });
}

/// The running app.
pub(super) struct AppHost(pub Ctx);

impl AppHost {
    fn scrcpy_ui(&self) -> Rc<crate::scrcpy_ui::Scrcpy> {
        crate::scrcpy_ui::get(&self.0)
    }
}

impl Host for AppHost {
    fn runtime(&self) -> tokio::runtime::Handle {
        self.0.hub.runtime()
    }

    fn scrcpy(&self) -> Option<PathBuf> {
        self.0.scrcpy_program()
    }

    fn routes(&self) -> Vec<Route> {
        let Some(adb) = self.0.adb() else { return Vec::new() };
        let ui = self.scrcpy_ui();
        let best = ui.stream_target();
        // The bridge a second time only when the cable came first.
        let second = ui.wireless.bridge_serial().filter(|b| b.is_bridge() && Some(b) != best.as_ref());
        best.into_iter().chain(second).map(|serial| Route { adb: adb.clone(), serial }).collect()
    }

    fn blocker(&self) -> Option<String> {
        self.scrcpy_ui().blocker()
    }

    fn clipboard(&self) -> ClipboardRules {
        ClipboardRules {
            autosync: self.0.settings.borrow().clipboard_autosync,
            linked: self.0.state.with(|d| d.is_active()),
        }
    }

    fn phone_clipboard(&self, text: Zeroizing<String>) {
        // The link may have come up since the session started.
        if self.clipboard().engine_sync() && !text.is_empty() {
            crate::features::start(&self.0).clipboard.copy_text(&text);
        }
    }

    fn sent_to_phone(&self, text: &str) {
        crate::features::start(&self.0).clipboard.expect_from_phone(text);
    }

    fn sound_has_a_stream(&self) -> bool {
        crate::features::phone_sound::has_its_own_stream()
    }

    fn hand_over(&self, what: Handed, on: &Session, at: Option<(f64, f64)>) {
        crate::features::hand_over::hand_over(&self.0, what, on, at);
    }

    fn notice(&self, text: &str) {
        self.0.toast(text);
    }

    fn input_refused(&self) {
        tell_input_refused(&self.0);
    }

    fn activity_changed(&self) {
        // Deferred: the session may be in the middle of something, and listeners read it again.
        let weak = Rc::downgrade(&self.scrcpy_ui());
        gtk::glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                s.sessions_changed();
            }
        });
    }

    fn true_mouse(&self, desktop: bool) -> bool {
        true_mouse(&self.0.settings.borrow().extra, desktop)
    }

    fn phone_sdk(&self) -> Option<u32> {
        self.0.state.with(|d| d.session.peer.as_ref().map(|p| p.sdk_int))
    }

    fn game_choice(&self, package: &str) -> Option<bool> {
        self.0.settings.borrow().extra.get(GAME_KEY)?.get("apps")?.get(package)?.as_bool()
    }

    fn set_game_choice(&self, package: &str, choice: Option<bool>) {
        self.0.update_settings(|s| set_game_choice(&mut s.extra, package, choice));
    }

    fn software_encoder(&self) -> Option<String> {
        let phone = self.0.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone()))?;
        known_encoder(&self.0.settings.borrow().extra, &phone, unix_seconds())
    }

    fn set_software_encoder(&self, name: Option<&str>) {
        let Some(phone) = self.0.state.with(|d| d.paired_summary().map(|p| p.peer_id.clone())) else { return };
        if name.is_some() || self.software_encoder().is_some() {
            self.0.update_settings(|s| remember_encoder(&mut s.extra, &phone, name, unix_seconds()));
        }
    }

    fn passes_gamepads(&self) -> bool {
        passes_gamepads(&self.0.settings.borrow().extra)
    }

    fn game_raw(&self) -> bool {
        let s = self.0.settings.borrow();
        s.extra.get(GAME_KEY).and_then(|g| g.get("raw")).and_then(|v| v.as_bool()).unwrap_or(true)
    }
}

type Json = serde_json::Map<String, serde_json::Value>;

/// The object under `key`, made when missing or something else.
fn object<'a>(at: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    let v = at.entry(key).or_insert(serde_json::Value::Null);
    if !v.is_object() {
        *v = Json::new().into();
    }
    v.as_object_mut()
}

fn game_settings(extra: &mut Json) -> Option<&mut Json> {
    object(extra, GAME_KEY)
}

fn set_game_choice(extra: &mut Json, package: &str, choice: Option<bool>) {
    let Some(apps) = game_settings(extra).and_then(|g| object(g, "apps")) else { return };
    match choice {
        Some(c) => apps.insert(package.to_owned(), c.into()),
        None => apps.remove(package),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_software_encoder_is_kept_per_phone_for_a_month() {
        let mut extra = serde_json::Map::new();
        remember_encoder(&mut extra, "j6", Some("OMX.google.h264.encoder"), 1_000);
        assert_eq!(known_encoder(&extra, "j6", 2_000).as_deref(), Some("OMX.google.h264.encoder"));
        assert_eq!(known_encoder(&extra, "vivo", 2_000), None);
        assert_eq!(known_encoder(&extra, "j6", 1_000 + ENCODER_LIFETIME), None);
        assert_eq!(known_encoder(&extra, "j6", 0), None, "the clock went back");
        remember_encoder(&mut extra, "j6", Some("not a name"), 1_000);
        assert_eq!(known_encoder(&extra, "j6", 2_000), None);
        remember_encoder(&mut extra, "j6", None, 1_000);
        assert_eq!(serde_json::Value::from(extra), serde_json::json!({"softwareEncoder": {}}));
    }

    #[test]
    fn controllers_are_passed_on_until_switched_off() {
        let mut extra = serde_json::Map::new();
        assert!(passes_gamepads(&extra));
        set_passes_gamepads(&mut extra, false);
        assert!(!passes_gamepads(&extra));
        set_passes_gamepads(&mut extra, true);
        assert!(passes_gamepads(&extra) && extra.is_empty(), "the same as never touched");
    }

    #[test]
    fn game_choices_are_kept_beside_other_settings() {
        let mut extra = serde_json::Map::new();
        extra.insert(GAME_KEY.into(), serde_json::json!({"raw": false, "apps": 3}));
        set_game_choice(&mut extra, "a.b", Some(true));
        set_game_choice(&mut extra, "c.d", Some(false));
        set_game_choice(&mut extra, "a.b", None);
        assert_eq!(serde_json::Value::from(extra), serde_json::json!({"gameMode": {"raw": false, "apps": {"c.d": false}}}));
    }
}
