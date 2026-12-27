//! The icons of the playing app's own buttons, asked for once each.

use conduit_ffi::PlayerButtonInfo;
use gtk::gdk;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

const CAPACITY: usize = 64;
const MAX_SIDE: i32 = 256;

#[derive(Clone, Debug, PartialEq)]
pub enum Icon<T = gdk::Texture> {
    Image(T),
    /// The app has none that works as an icon: the label is shown.
    Missing,
    /// On its way.
    Coming,
}

type Key = (String, u32);

pub struct Icons<T = gdk::Texture> {
    known: RefCell<HashMap<Key, Option<T>>>,
    /// By button: shown while its next icon (liked, not liked) is on its way.
    latest: RefCell<HashMap<(String, String), T>>,
    /// Which button waits for which icon.
    loading: RefCell<HashMap<Key, HashSet<String>>>,
    /// Answers for an earlier connection are dropped.
    generation: Cell<u64>,
}

impl<T> Default for Icons<T> {
    fn default() -> Self {
        Icons { known: RefCell::default(), latest: RefCell::default(), loading: RefCell::default(), generation: Cell::new(0) }
    }
}

impl<T: Clone> Icons<T> {
    pub fn get(&self, package: &str, b: &PlayerButtonInfo) -> Icon<T> {
        if b.icon == 0 {
            return Icon::Missing;
        }
        match self.known.borrow().get(&(package.to_owned(), b.icon)) {
            Some(Some(t)) => Icon::Image(t.clone()),
            Some(None) => Icon::Missing,
            None => match self.latest.borrow().get(&(package.to_owned(), b.id.clone())) {
                Some(t) => Icon::Image(t.clone()),
                None => Icon::Coming,
            },
        }
    }

    /// The icons to ask the phone for now, each with what [`Icons::arrived`] wants back.
    pub fn wanted(&self, package: &str, buttons: &[PlayerButtonInfo]) -> Vec<(u32, u64)> {
        let mut ask = Vec::new();
        for b in buttons.iter().filter(|b| b.icon != 0) {
            let key = (package.to_owned(), b.icon);
            let known = self.known.borrow().get(&key).cloned();
            if let Some(icon) = known {
                self.remember(package, &b.id, icon);
                continue;
            }
            let mut loading = self.loading.borrow_mut();
            let waiting = loading.entry(key).or_default();
            if waiting.is_empty() {
                ask.push((b.icon, self.generation.get()));
            }
            waiting.insert(b.id.clone());
        }
        ask
    }

    /// `answer`: nothing when the phone could not be asked, else its icon if it has one. Tells whether something new
    /// is there to show.
    pub fn arrived(&self, package: &str, icon: u32, asked: u64, answer: Option<Option<T>>) -> bool {
        if asked != self.generation.get() {
            return false;
        }
        let key = (package.to_owned(), icon);
        let waiting = self.loading.borrow_mut().remove(&key).unwrap_or_default();
        let Some(found) = answer else { return false };
        for id in waiting {
            self.remember(package, &id, found.clone());
        }
        let mut known = self.known.borrow_mut();
        if known.len() >= CAPACITY {
            known.clear();
        }
        known.insert(key, found);
        true
    }

    pub fn clear(&self) {
        self.generation.set(self.generation.get() + 1);
        self.known.borrow_mut().clear();
        self.latest.borrow_mut().clear();
        self.loading.borrow_mut().clear();
    }

    fn remember(&self, package: &str, button: &str, icon: Option<T>) {
        let Some(t) = icon else { return };
        let mut latest = self.latest.borrow_mut();
        if latest.len() >= CAPACITY {
            latest.clear();
        }
        latest.insert((package.to_owned(), button.to_owned()), t);
    }
}

pub fn decode(png: Vec<u8>) -> Option<gdk::Texture> {
    let t = gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(png)).ok()?;
    (t.width().max(t.height()) <= MAX_SIDE).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(id: &str, icon: u32) -> PlayerButtonInfo {
        PlayerButtonInfo { id: id.into(), label: id.into(), icon }
    }

    #[test]
    fn each_icon_is_asked_for_once() {
        let i: Icons<u8> = Icons::default();
        let (like, shuffle) = (button("like", 1), button("shuffle", 1));
        assert_eq!(i.get("app", &like), Icon::Coming);
        assert_eq!(i.wanted("app", &[like.clone(), shuffle.clone(), button("none", 0)]), [(1, 0)]);
        assert!(i.wanted("app", std::slice::from_ref(&like)).is_empty());
        assert!(i.arrived("app", 1, 0, Some(Some(7))));
        assert_eq!((i.get("app", &like), i.get("app", &shuffle)), (Icon::Image(7), Icon::Image(7)));
        assert!(i.wanted("app", &[like]).is_empty());
        assert_eq!(i.get("app", &button("none", 0)), Icon::Missing);
    }

    #[test]
    fn a_button_keeps_its_last_icon_until_the_next_one_is_there() {
        let i: Icons<u8> = Icons::default();
        i.wanted("app", &[button("like", 1)]);
        i.arrived("app", 1, 0, Some(Some(7)));
        assert_eq!(i.get("app", &button("like", 2)), Icon::Image(7));
        assert_eq!(i.wanted("app", &[button("like", 2)]), [(2, 0)]);
        i.arrived("app", 2, 0, Some(Some(8)));
        assert_eq!(i.get("app", &button("like", 2)), Icon::Image(8));
        // Another app's button of the same name starts empty.
        assert_eq!(i.get("other", &button("like", 2)), Icon::Coming);
    }

    #[test]
    fn a_missing_icon_is_not_asked_for_again_a_lost_question_is() {
        let i: Icons<u8> = Icons::default();
        i.wanted("app", &[button("a", 1), button("b", 2)]);
        assert!(i.arrived("app", 1, 0, Some(None)));
        assert!(!i.arrived("app", 2, 0, None));
        assert_eq!(i.get("app", &button("a", 1)), Icon::Missing);
        assert_eq!(i.wanted("app", &[button("a", 1), button("b", 2)]), [(2, 0)]);
    }

    #[test]
    fn answers_for_an_earlier_connection_are_dropped() {
        let i: Icons<u8> = Icons::default();
        i.wanted("app", &[button("a", 1)]);
        i.clear();
        assert!(!i.arrived("app", 1, 0, Some(Some(7))));
        assert_eq!(i.get("app", &button("a", 1)), Icon::Coming);
        assert_eq!(i.wanted("app", &[button("a", 1)]), [(1, 1)]);
    }
}
