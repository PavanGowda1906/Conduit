//! Where the phone is shown and when: the settings of the pane, and the rules that open and close it.
//!
//! While something is mirrored the phone is always on screen, whatever the settings say. Without a
//! mirror the settings decide: only when opened (the default), beside every page, or in its own window.

use crate::ui::Ctx;
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Place {
    /// Only when the user opens it.
    #[default]
    OnDemand,
    /// Always there, beside the pages.
    Beside,
    OwnWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    Left,
    #[default]
    Right,
}

/// When the phone's buttons show while the pane has no toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Buttons {
    Hover,
    #[default]
    Always,
}

/// Everything the Settings page offers for the pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanePrefs {
    pub place: Place,
    pub side: Side,
    /// Each page remembers whether the phone is beside it.
    pub per_page: bool,
    pub buttons: Buttons,
    /// The phone's own window stays above the others.
    pub on_top: bool,
}

impl Default for PanePrefs {
    fn default() -> Self {
        PanePrefs { place: Place::default(), side: Side::default(), per_page: true, buttons: Buttons::default(), on_top: false }
    }
}

/// The settings as they are now.
pub fn get(ctx: &Ctx) -> PanePrefs {
    PanePrefs::read(&ctx.settings.borrow().extra)
}

/// Changes them: `place::edit(ctx, |p| p.side = Side::Left)`. The pane follows by itself.
pub fn edit(ctx: &Ctx, f: impl FnOnce(&mut PanePrefs)) {
    let mut p = get(ctx);
    let before = p;
    f(&mut p);
    if p != before {
        ctx.update_settings(|s| p.write(&mut s.extra));
    }
}

const KEY: &str = "conduit.phone.pane";

fn pick<T: Copy>(o: &Map<String, Value>, key: &str, all: &[(&str, T)]) -> Option<T> {
    let v = o.get(key)?.as_str()?;
    all.iter().find(|(n, _)| *n == v).map(|(_, t)| *t)
}

fn name<T: PartialEq>(all: &[(&'static str, T)], v: T) -> Value {
    all.iter().find(|(_, t)| *t == v).map_or("", |(n, _)| *n).into()
}

const PLACES: [(&str, Place); 3] = [("open", Place::OnDemand), ("beside", Place::Beside), ("window", Place::OwnWindow)];
const SIDES: [(&str, Side); 2] = [("left", Side::Left), ("right", Side::Right)];
const BUTTONS: [(&str, Buttons); 2] = [("hover", Buttons::Hover), ("always", Buttons::Always)];

impl PanePrefs {
    pub fn read(extra: &Map<String, Value>) -> PanePrefs {
        let d = PanePrefs::default();
        let Some(o) = extra.get(KEY).and_then(Value::as_object) else { return d };
        let flag = |k: &str, d: bool| o.get(k).and_then(Value::as_bool).unwrap_or(d);
        PanePrefs {
            place: pick(o, "place", &PLACES).unwrap_or(d.place),
            side: pick(o, "side", &SIDES).unwrap_or(d.side),
            per_page: flag("perPage", d.per_page),
            buttons: pick(o, "buttons", &BUTTONS).unwrap_or(d.buttons),
            on_top: flag("onTop", d.on_top),
        }
    }

    /// Keeps what else is stored beside it (the pages the phone was hidden on).
    pub fn write(&self, extra: &mut Map<String, Value>) {
        let e = extra.entry(KEY).or_insert_with(|| Value::Object(Map::new()));
        if !e.is_object() {
            *e = Value::Object(Map::new());
        }
        let Some(o) = e.as_object_mut() else { return };
        o.insert("place".into(), name(&PLACES, self.place));
        o.insert("side".into(), name(&SIDES, self.side));
        o.insert("perPage".into(), self.per_page.into());
        o.insert("buttons".into(), name(&BUTTONS, self.buttons));
        o.insert("onTop".into(), self.on_top.into());
    }
}

/// The pages the phone was opened or closed on, by page key.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Memory(HashMap<String, bool>);

/// Used for every page while pages don't remember on their own.
const EVERY: &str = "*";

impl Memory {
    pub fn read(extra: &Map<String, Value>) -> Memory {
        let pages = extra.get(KEY).and_then(|v| v.get("pages")).and_then(Value::as_object);
        Memory(pages.into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_bool()?))).collect())
    }

    pub fn write(&self, extra: &mut Map<String, Value>) {
        if let Some(o) = extra.entry(KEY).or_insert_with(|| Value::Object(Map::new())).as_object_mut() {
            o.insert("pages".into(), self.0.iter().map(|(k, v)| (k.clone(), Value::from(*v))).collect::<Map<_, _>>().into());
        }
    }

    fn key(p: &PanePrefs, page: &str) -> String {
        if p.per_page { page } else { EVERY }.to_owned()
    }

    /// The phone was opened or closed on `page`.
    pub fn set(&mut self, p: &PanePrefs, page: &str, open: bool) {
        self.0.insert(Memory::key(p, page), open);
    }

    /// Whether the pane is open on `page` without a mirror.
    pub fn wants(&self, p: &PanePrefs, page: &str) -> bool {
        match p.place {
            Place::OwnWindow => false,
            Place::OnDemand => self.0.get(&Memory::key(p, page)).copied().unwrap_or(false),
            Place::Beside => self.0.get(&Memory::key(p, page)).copied().unwrap_or(true),
        }
    }
}

/// Whether the pane is open. `busy`: a picture, one on its way, or the reason why there is none;
/// `popped`: it is in the phone's own window.
pub fn open(p: &PanePrefs, m: &Memory, page: &str, busy: bool, popped: bool) -> bool {
    !popped && (busy || m.wants(p, page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mirror_is_always_visible() {
        for place in [Place::OnDemand, Place::Beside, Place::OwnWindow] {
            let p = PanePrefs { place, ..Default::default() };
            let mut m = Memory::default();
            m.set(&p, "files", false);
            assert!(open(&p, &m, "files", true, false));
            assert!(!open(&p, &m, "files", true, true), "it is in its own window then");
        }
    }

    #[test]
    fn by_default_the_phone_is_there_only_when_opened() {
        let p = PanePrefs::default();
        let mut m = Memory::default();
        assert!(!open(&p, &m, "home", false, false));
        m.set(&p, "home", true);
        assert!(open(&p, &m, "home", false, false) && !open(&p, &m, "files", false, false));
        let every = PanePrefs { per_page: false, ..p };
        assert!(!open(&every, &m, "home", false, false));
        m.set(&every, "home", true);
        assert!(open(&every, &m, "files", false, false));
    }

    #[test]
    fn beside_the_app_it_can_still_be_hidden_on_a_page() {
        let p = PanePrefs { place: Place::Beside, ..Default::default() };
        let mut m = Memory::default();
        assert!(open(&p, &m, "home", false, false));
        m.set(&p, "files", false);
        assert!(open(&p, &m, "home", false, false) && !open(&p, &m, "files", false, false));
    }

    #[test]
    fn settings_come_back_as_they_were_and_bad_ones_are_ignored() {
        let mut extra = Map::new();
        assert_eq!(PanePrefs::read(&extra), PanePrefs::default());
        let p = PanePrefs { place: Place::OwnWindow, side: Side::Left, per_page: false, buttons: Buttons::Hover, on_top: true };
        let mut m = Memory::default();
        m.set(&PanePrefs::default(), "files", false);
        m.write(&mut extra);
        p.write(&mut extra);
        assert_eq!((PanePrefs::read(&extra), Memory::read(&extra)), (p, m));
        extra.insert(KEY.into(), serde_json::json!({"place": 3, "side": "up", "onTop": "yes"}));
        assert_eq!(PanePrefs::read(&extra), PanePrefs::default());
        extra.insert(KEY.into(), "x".into());
        p.write(&mut extra);
        assert_eq!(PanePrefs::read(&extra), p);
    }
}
