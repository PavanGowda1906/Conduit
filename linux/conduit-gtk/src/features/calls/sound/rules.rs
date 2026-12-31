//! What is offered, said and chosen (pure; `CallSound.swift` and `SoundDevices.swift` on the Mac).

use crate::toasts::call_elapsed;
use conduit_ffi::CallControlsInfo;
use conduit_mirror::call_sound::Ability;
use std::path::Path;

type Extra = serde_json::Map<String, serde_json::Value>;

/// `Settings::extra` keys. Both buttons are offered during a call (bool, on until the user turns it off).
const KEY_WANTED: &str = "call_sound";
/// The user has read what recording a call means ([`question`]).
const KEY_KNOWN: &str = "call_recording_known";

/// Nothing starts without a click, so it is on until the user turns it off.
pub fn is_wanted(extra: &Extra) -> bool {
    extra.get(KEY_WANTED).and_then(serde_json::Value::as_bool).unwrap_or(true)
}

pub fn set_wanted(extra: &mut Extra, on: bool) {
    extra.insert(KEY_WANTED.into(), on.into());
}

pub fn is_known(extra: &Extra) -> bool {
    extra.get(KEY_KNOWN).and_then(serde_json::Value::as_bool).unwrap_or(false)
}

pub fn set_known(extra: &mut Extra) {
    extra.insert(KEY_KNOWN.into(), true.into());
}

pub const UNKNOWN: &str = "Shows once the phone is connected with the cable or Screen over Wi-Fi is on";
pub const OFF: &str = "Off. The buttons for it don't show during a call";
pub const NO_ALERTS: &str = "Needs Call alerts";
/// `cargo build --no-default-features`, or without the helper for the phone.
pub const NOT_BUILT: &str = "This build of Conduit leaves it out";

/// In Settings: what there is, or why not.
pub fn ability_line(a: Ability) -> String {
    let talk = if a.sdk < 33 {
        "To talk through this computer the phone needs Android 13 or newer"
    } else {
        "This phone lets no computer talk in its calls"
    };
    match (a.can_record, a.can_talk) {
        (true, true) => "While you are in a call: Record, and Talk on this computer with its microphone and speakers".into(),
        (false, true) => {
            "While you are in a call: Talk on this computer with its microphone and speakers. This phone lets no computer record its calls".into()
        }
        (true, false) => format!("While you are in a call: Record. {talk}"),
        (false, false) if a.sdk < 30 => {
            "To record calls the phone needs Android 11 or newer, to talk through this computer Android 13".into()
        }
        (false, false) => "This phone keeps the sound of its calls to itself".into(),
    }
}

/// Before the first recording.
pub fn question(folder: &str) -> String {
    format!(
        "Both sides of the call are saved to a file on this computer, in {folder}. In many places you must tell the other person first; Conduit doesn't do that for you."
    )
}

pub const NO_SOUND: &str = "The phone gave out no sound of this call, so nothing was saved";
pub const NO_WAY: &str = "This phone did not let the computer into the call. It goes on as before.";
pub const LOST: &str = "The connection to the phone broke. The call goes on there, with its own microphone.";
pub const WAITING: &str = "The phone doesn't hear this computer right now, so its own microphone is on";
pub const NOT_YET: &str = "No sound of the call has come from the phone yet";
pub const NO_MICROPHONE: &str = "This computer has no microphone to talk with";
pub const NOT_STARTED: &str = "This computer's microphone and speakers did not start";
pub const OTHER_DEVICE: &str = "The chosen microphone or speaker did not start, so the call uses what the system uses";
pub const ECHO: &str = "Use headphones, or the other person hears themselves: the GStreamer plugin webrtcdsp is missing";

/// `Videos › Conduit`, or its last two parts outside the user's own folder.
pub fn folder_name(folder: &Path, home: &Path) -> String {
    let words = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>();
    match folder.strip_prefix(home) {
        Ok(rest) if !rest.as_os_str().is_empty() => words(rest).join(" › "),
        _ => {
            let all = words(folder);
            let parts = all.get(1..).unwrap_or_default();
            if parts.is_empty() { "/".into() } else { parts[parts.len().saturating_sub(2)..].join(" › ") }
        }
    }
}

/// Whose microphone and speaker the call uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    #[default]
    Phone,
    Moving,
    Here,
}

/// How the sound of the running call stands on this computer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    pub can_record: bool,
    pub can_talk: bool,
    pub place: Place,
    /// The user muted themselves on this computer.
    pub is_muted: bool,
    /// Local epoch ms: the file is open and sound has come.
    pub recording_since: Option<i64>,
    /// Asked for, no sound yet.
    pub is_starting: bool,
}

impl Standing {
    pub fn is_recording(&self) -> bool {
        self.recording_since.is_some() || self.is_starting
    }

    /// Then the call stays in sight: nobody may forget that a microphone or a recording is on.
    pub fn is_active(&self) -> bool {
        self.place != Place::Phone || self.is_recording()
    }

    /// The phone's buttons as they are while this computer has the call: its microphone is off for good reason, and
    /// where the phone would play doesn't matter.
    pub fn controls(&self, phone: Option<CallControlsInfo>) -> Option<CallControlsInfo> {
        let mut c = phone?;
        if self.place != Place::Phone {
            (c.can_mute, c.is_muted) = (true, self.is_muted);
            (c.can_route, c.route) = (false, None);
            c.routes.clear();
        }
        Some(c)
    }

    /// `Recording · 0:42`
    pub fn line(&self, now: i64) -> Option<String> {
        self.recording_since.map(|t| format!("Recording · {}", call_elapsed(t, now)))
    }
}

/// Something this computer can listen or play with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// The sound server's name for it, the same after it was unplugged and after a restart.
    pub id: String,
    pub name: String,
}

impl Device {
    /// Kept with its name, so that one that isn't there still has it.
    pub fn load(extra: &Extra, key: &str) -> Option<Device> {
        let v = extra.get(key)?;
        let word = |k: &str| v.get(k)?.as_str().map(str::to_owned);
        Some(Device { id: word("id").filter(|i| !i.is_empty())?, name: word("name")? })
    }

    pub fn store(this: Option<&Device>, extra: &mut Extra, key: &str) {
        match this {
            Some(d) => extra.insert(key.to_owned(), serde_json::json!({ "id": d.id, "name": d.name })),
            None => extra.remove(key),
        };
    }
}

const AS_SYSTEM: &str = "Same as the system";

/// The devices for one direction, and the one the user wants for calls.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub all: Vec<Device>,
    /// What the system uses.
    pub usual: Option<Device>,
    /// `None`: whatever the system uses.
    pub wanted: Option<Device>,
}

impl Choice {
    /// It was unplugged or is out of reach. The choice stays for when it is back.
    pub fn is_missing(&self) -> bool {
        self.wanted.as_ref().is_some_and(|w| !self.all.iter().any(|d| d.id == w.id))
    }

    /// `None`: the system decides.
    pub fn used(&self) -> Option<&Device> {
        let w = self.wanted.as_ref()?;
        self.all.iter().find(|d| d.id == w.id)
    }

    /// The one a call has now.
    pub fn name(&self) -> &str {
        self.used().or(self.usual.as_ref()).map_or("None", |d| &d.name)
    }

    /// `Same as the system (Built-in Speakers)`
    pub fn usual_title(&self) -> String {
        self.usual.as_ref().map_or(AS_SYSTEM.into(), |u| format!("{AS_SYSTEM} ({})", u.name))
    }

    /// What the menu lists: the system's, each device, and the chosen one while it is gone.
    pub fn titles(&self) -> Vec<String> {
        let gone = self.wanted.as_ref().filter(|_| self.is_missing()).map(|w| format!("{}, not connected", w.name));
        std::iter::once(self.usual_title()).chain(self.all.iter().map(|d| d.name.clone())).chain(gone).collect()
    }

    /// A line of [`Choice::titles`] where there is little room: the device itself.
    pub fn short(title: &str) -> &str {
        title.strip_prefix(AS_SYSTEM).and_then(|t| t.strip_prefix(" (")?.strip_suffix(')')).unwrap_or(title)
    }

    /// Its line in [`Choice::titles`].
    pub fn selected(&self) -> usize {
        match &self.wanted {
            None => 0,
            Some(w) => self.all.iter().position(|d| d.id == w.id).unwrap_or(self.all.len()) + 1,
        }
    }

    /// What a click on that line means; `None`: nothing changes.
    pub fn picked(&self, line: usize) -> Option<Option<Device>> {
        let new = match line {
            0 => None,
            n => Some(self.all.get(n - 1)?.clone()),
        };
        (new.as_ref().map(|d| &d.id) != self.wanted.as_ref().map(|d| &d.id)).then_some(new)
    }

    /// In a call, when the chosen one has gone.
    pub fn gone_line(&self, uses: &str) -> Option<String> {
        let w = self.wanted.as_ref().filter(|_| self.is_missing())?;
        Some(format!("{} is not connected, so the call {uses} {}", w.name, self.name()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conduit_ffi::CallRoute;

    #[test]
    fn is_offered_until_the_user_turns_it_off() {
        let mut extra = Extra::new();
        assert!(is_wanted(&extra) && !is_known(&extra));
        set_wanted(&mut extra, false);
        set_known(&mut extra);
        assert!(!is_wanted(&extra) && is_known(&extra));
        assert!(crate::features::calls::call_alerts_on(&extra), "calls still show");
        set_wanted(&mut extra, true);
        assert!(is_wanted(&extra));
    }

    #[test]
    fn says_what_the_phone_allows_or_why_not() {
        let line = |sdk, can_record, can_talk| ability_line(Ability { sdk, can_record, can_talk });
        assert!(line(36, true, true).contains("Record, and Talk on this computer"));
        assert!(line(31, true, false).ends_with("needs Android 13 or newer"));
        assert!(line(34, true, false).ends_with("lets no computer talk in its calls"));
        assert!(line(34, false, true).ends_with("lets no computer record its calls"));
        assert!(line(28, false, false).contains("Android 11 or newer"));
        assert!(line(34, false, false).contains("to itself"));
    }

    #[test]
    fn buttons_while_this_computer_has_the_call() {
        let phone = CallControlsInfo {
            can_mute: false,
            can_hold: true,
            can_keypad: true,
            can_route: true,
            needs_allowing: false,
            is_muted: true,
            is_on_hold: false,
            route: Some(CallRoute::Speaker),
            routes: vec![CallRoute::Earpiece, CallRoute::Speaker],
        };
        let mut s = Standing::default();
        assert_eq!(s.controls(Some(phone.clone())), Some(phone.clone()));
        s.place = Place::Moving;
        let here = s.controls(Some(phone.clone())).unwrap();
        assert!(here.can_mute && !here.is_muted && here.can_hold && here.can_keypad);
        assert!(!here.can_route && here.route.is_none() && here.routes.is_empty());
        s.is_muted = true;
        assert!(s.controls(Some(phone)).unwrap().is_muted);
        assert!(s.controls(None).is_none() && s.is_active());
    }

    #[test]
    fn a_running_recording_shows() {
        let mut s = Standing::default();
        assert!(!s.is_active() && s.line(0).is_none());
        s.is_starting = true;
        assert!(s.is_active() && s.line(0).is_none());
        s.recording_since = Some(1_000);
        assert_eq!(s.line(103_000).as_deref(), Some("Recording · 1:42"));
    }

    #[test]
    fn says_where_a_recording_goes() {
        let name = |p: &str| folder_name(Path::new(p), Path::new("/home/ana"));
        assert_eq!(name("/home/ana/Videos/Conduit"), "Videos › Conduit");
        assert_eq!(name("/mnt/disk/a/b"), "a › b");
        assert_eq!(name("/home/anabel/x"), "anabel › x");
        assert_eq!(name("/home/ana"), "home › ana");
        assert_eq!(name("/"), "/");
        assert!(question("Videos › Conduit").contains("on this computer, in Videos › Conduit."));
    }

    fn device(id: &str, name: &str) -> Device {
        Device { id: id.into(), name: name.into() }
    }

    #[test]
    fn the_system_decides_until_the_user_does() {
        let (own, buds) = (device("own", "Built-in Speakers"), device("buds", "Buds"));
        let mut c = Choice { all: vec![own.clone(), buds.clone()], usual: Some(own), wanted: None };
        assert_eq!((c.used(), c.name(), c.selected()), (None, "Built-in Speakers", 0));
        assert_eq!(c.titles(), ["Same as the system (Built-in Speakers)", "Built-in Speakers", "Buds"]);
        assert_eq!(c.titles().iter().map(|t| Choice::short(t)).collect::<Vec<_>>(), ["Built-in Speakers", "Built-in Speakers", "Buds"]);
        assert_eq!(Choice::short("Same as the system"), "Same as the system");
        assert_eq!(c.picked(0), None, "nothing new");
        assert_eq!(c.picked(2), Some(Some(buds.clone())));
        c.wanted = Some(buds.clone());
        assert_eq!((c.used(), c.name(), c.selected()), (Some(&buds), "Buds", 2));
        assert_eq!((c.picked(2), c.picked(0)), (None, Some(None)));
        assert_eq!((Choice::default().name(), Choice::default().titles()), ("None", vec!["Same as the system".to_owned()]));
    }

    #[test]
    fn one_that_is_gone_is_wanted_again_when_it_is_back() {
        let (own, buds) = (device("own", "Built-in Speakers"), device("buds", "Buds"));
        let mut c = Choice { all: vec![own.clone()], usual: Some(own), wanted: Some(buds.clone()) };
        assert!(c.is_missing() && c.used().is_none());
        assert_eq!((c.titles().last().map(String::as_str), c.selected()), (Some("Buds, not connected"), 2));
        assert_eq!(c.picked(2), None, "a click on it changes nothing");
        assert_eq!(c.gone_line("plays on").as_deref(), Some("Buds is not connected, so the call plays on Built-in Speakers"));
        // It can come back with another name.
        c.all.insert(0, device("buds", "Buds Pro"));
        assert!(!c.is_missing() && c.name() == "Buds Pro" && c.gone_line("plays on").is_none());
    }

    #[test]
    fn a_choice_is_kept_with_its_name() {
        let mut extra = Extra::new();
        assert_eq!(Device::load(&extra, "k"), None);
        let buds = device("bluez_output.AA", "Buds");
        Device::store(Some(&buds), &mut extra, "k");
        assert_eq!(Device::load(&extra, "k"), Some(buds));
        extra.insert("bad".into(), serde_json::json!({ "id": "", "name": "x" }));
        assert_eq!(Device::load(&extra, "bad"), None);
        Device::store(None, &mut extra, "k");
        assert!(!extra.contains_key("k"));
    }
}
