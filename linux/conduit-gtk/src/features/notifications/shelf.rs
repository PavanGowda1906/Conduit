//! The phone's alerts as this computer holds them: the ones on the phone now, and the ones that
//! left it (the Mac's `AlertShelf`). Memory only.
//!
//! `hiding` is "Hide Sensitive Apps". Which apps it means is decided when an alert is read from the
//! phone, so an alert that came in while it was off is marked, and covered once it is on.

use super::{is_local_key, HistoryEntry, MAX_HISTORY};
use conduit_ffi::NotificationItem;
use std::collections::{HashMap, HashSet, VecDeque};

/// The same alert without its content, as the core gives it for a hidden app.
fn covered(item: &NotificationItem) -> NotificationItem {
    let live = item.live.clone().map(|l| conduit_ffi::LiveItem { short: String::new(), ..l });
    NotificationItem { redacted: true, title: String::new(), text: String::new(), otp: None, live, ..item.clone() }
}

#[derive(Default)]
pub struct AlertShelf {
    active: HashMap<String, NotificationItem>,
    /// Off the list by "Clear all", while it can still be undone: the phone has them yet.
    held: HashMap<String, NotificationItem>,
    /// Newest first.
    earlier: VecDeque<HistoryEntry>,
    /// Keys of alerts that came in open, so nobody asked whether their app is a sensitive one.
    unchecked: HashSet<String>,
}

impl AlertShelf {
    pub fn active(&self) -> &HashMap<String, NotificationItem> {
        &self.active
    }

    pub fn earlier(&self) -> &VecDeque<HistoryEntry> {
        &self.earlier
    }

    pub fn keep(&mut self, item: NotificationItem, hiding: bool) {
        if hiding || item.redacted || is_local_key(&item.key) {
            self.unchecked.remove(&item.key);
        } else {
            self.unchecked.insert(item.key.clone());
        }
        // The same alert again stays off the list; one with news comes back.
        let held = self.held.remove(&item.key).is_some_and(|h| h.post_time_ms >= item.post_time_ms);
        if held { &mut self.held } else { &mut self.active }.insert(item.key.clone(), item);
    }

    /// Takes every alert that can be cleared off the list, and says which.
    pub fn hold(&mut self) -> Vec<String> {
        let keys: Vec<String> = self.active.values().filter(|i| !i.is_ongoing).map(|i| i.key.clone()).collect();
        for key in &keys {
            self.held.extend(self.active.remove_entry(key));
        }
        keys
    }

    /// Those of `keys` that are still held are on the list again.
    pub fn give_back(&mut self, keys: &[String]) {
        for key in keys {
            self.active.extend(self.held.remove_entry(key));
        }
    }

    /// Those of `keys` that are still held.
    pub fn still_held(&self, keys: &[String]) -> Vec<String> {
        keys.iter().filter(|k| self.held.contains_key(*k)).cloned().collect()
    }

    /// It left the phone. Ongoing rows, what ran and test alerts are not worth keeping.
    pub fn retire(&mut self, key: &str, now_ms: i64) {
        let Some(item) = self.active.remove(key).or_else(|| self.held.remove(key)) else { return };
        let checked = !self.unchecked.remove(key);
        if item.is_ongoing || item.live.is_some() || is_local_key(key) {
            return;
        }
        self.earlier.retain(|e| e.item.key != key);
        self.earlier.push_front(HistoryEntry { item, removed_ms: now_ms, checked });
        self.earlier.truncate(MAX_HISTORY);
    }

    /// The phone's whole list. What is missing from it left while nobody listened; test alerts are
    /// this computer's own and stay.
    pub fn sync(&mut self, items: &[NotificationItem], hiding: bool, now_ms: i64) {
        let here: HashSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        let mut gone: Vec<(i64, String)> = self
            .active
            .values()
            .chain(self.held.values())
            .filter(|i| !is_local_key(&i.key) && !here.contains(i.key.as_str()))
            .map(|i| (i.post_time_ms, i.key.clone()))
            .collect();
        gone.sort();
        for (_, key) in gone {
            self.retire(&key, now_ms);
        }
        for item in items {
            self.keep(item.clone(), hiding);
        }
    }

    /// The same list read again after `hiding` changed: rows show anew. Which rows there are is up
    /// to the event stream, and a newer version of an alert stays.
    pub fn show_again(&mut self, items: Vec<NotificationItem>, hiding: bool) {
        for item in items {
            if self.active.get(&item.key).or(self.held.get(&item.key)).is_some_and(|shown| shown.post_time_ms <= item.post_time_ms) {
                self.keep(item, hiding);
            }
        }
    }

    /// "Hide Sensitive Apps" was switched on. What came in before is covered at once, whether or not
    /// the phone answers now; the next reading brings back what need not be hidden. Only the phone's
    /// list says which apps it means, and what left the phone is no longer on it: that goes. Returns
    /// the keys of the covered alerts.
    pub fn cover_unchecked(&mut self) -> Vec<String> {
        self.earlier.retain(|e| e.checked);
        let mut keys = Vec::new();
        for key in &self.unchecked {
            if let Some(item) = self.active.get_mut(key).or(self.held.get_mut(key)) {
                *item = covered(item);
                keys.push(key.clone());
            }
        }
        keys
    }

    /// Off the list without a trace.
    pub fn remove(&mut self, key: &str) {
        self.active.remove(key);
        self.unchecked.remove(key);
    }

    pub fn drop_tests(&mut self) {
        self.active.retain(|k, _| !is_local_key(k));
    }

    pub fn forget_earlier(&mut self) {
        self.earlier.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::notifications::TEST_KEY_PREFIX;

    fn alert(key: &str, at: i64, text: &str) -> NotificationItem {
        NotificationItem {
            key: key.into(),
            package: "com.example.app".into(),
            app_label: "App".into(),
            post_time_ms: at,
            is_ongoing: false,
            is_silent: false,
            is_call: false,
            live: None,
            is_sensitive: false,
            redacted: false,
            title: "Title".into(),
            text: text.into(),
            otp: Some("482913".into()),
            actions: vec![],
        }
    }

    fn earlier(s: &AlertShelf) -> Vec<&str> {
        s.earlier().iter().map(|e| e.item.key.as_str()).collect()
    }

    fn active(s: &AlertShelf) -> Vec<&str> {
        let mut keys: Vec<&str> = s.active().keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn ongoing_and_dropped_alerts_leave_no_trace() {
        let mut s = AlertShelf::default();
        s.keep(NotificationItem { is_ongoing: true, ..alert("music", 0, "x") }, true);
        s.keep(alert("gone", 0, "x"), true);
        s.retire("music", 1);
        s.sync(&[], true, 2);
        assert!(s.active().is_empty());
        assert_eq!(earlier(&s), ["gone"]);
        s.keep(alert("dropped", 0, "x"), true);
        s.remove("dropped");
        assert_eq!(earlier(&s), ["gone"]);
        s.forget_earlier();
        assert!(s.earlier().is_empty());
    }

    /// "Clear all" with its undo: only what was there at the click, and nothing new gets lost.
    #[test]
    fn what_is_cleared_can_come_back() {
        let mut s = AlertShelf::default();
        s.keep(NotificationItem { is_ongoing: true, ..alert("music", 0, "x") }, true);
        for key in ["a", "b", "c", "d"] {
            s.keep(alert(key, 1, "x"), true);
        }
        let mut keys = s.hold();
        keys.sort();
        assert_eq!((active(&s), keys.join(" ").as_str()), (vec!["music"], "a b c d"));
        s.keep(alert("later", 2, "x"), true);
        s.keep(alert("a", 1, "x"), true);
        s.keep(alert("b", 5, "one more message"), true);
        s.retire("c", 9);
        assert_eq!(active(&s), ["b", "later", "music"], "news come back, the same alert does not");
        assert_eq!(earlier(&s), ["c"], "gone from the phone meanwhile");
        let mut left = s.still_held(&keys);
        left.sort();
        assert_eq!(left, ["a", "d"], "this is what the phone is told");
        s.sync(&[alert("a", 1, "x"), alert("b", 5, "x"), alert("later", 2, "x")], true, 10);
        assert_eq!(active(&s), ["b", "later"]);
        assert_eq!(earlier(&s), ["d", "c"]);
        s.give_back(&keys);
        assert_eq!(active(&s), ["a", "b", "later"]);
        assert!(s.still_held(&keys).is_empty());
    }

    #[test]
    fn hiding_also_covers_what_is_being_cleared() {
        let mut s = AlertShelf::default();
        s.keep(alert("bank", 1, "content"), false);
        let keys = s.hold();
        s.cover_unchecked();
        s.give_back(&keys);
        assert!(s.active()["bank"].redacted);
    }

    #[test]
    fn a_sync_keeps_what_left_meanwhile_newest_first() {
        let mut s = AlertShelf::default();
        for (key, at) in [("old", 1), ("new", 9), ("mid", 5), ("stays", 7)] {
            s.keep(alert(key, at, "x"), true);
        }
        let test = format!("{TEST_KEY_PREFIX}1");
        s.keep(alert(&test, 3, "x"), true);
        s.sync(&[alert("stays", 7, "x"), alert("fresh", 10, "x")], true, 20);
        assert_eq!(active(&s), [test.as_str(), "fresh", "stays"]);
        assert_eq!(earlier(&s), ["new", "mid", "old"]);
        s.drop_tests();
        assert_eq!(active(&s), ["fresh", "stays"]);
    }

    /// Switched on, "Hide Sensitive Apps" also holds for what came in while it was off, on the list
    /// and under Earlier, even when the phone does not answer.
    #[test]
    fn hiding_covers_what_came_in_open() {
        let mut s = AlertShelf::default();
        s.keep(alert("open, left", 0, "content"), false);
        s.retire("open, left", 1);
        s.keep(alert("checked, left", 0, "content"), true);
        s.retire("checked, left", 2);
        s.keep(alert("open", 0, "content"), false);
        s.keep(alert("checked", 0, "content"), true);
        let test = format!("{TEST_KEY_PREFIX}1");
        s.keep(alert(&test, 0, "content"), false);
        assert_eq!(s.cover_unchecked(), ["open"]);
        let open = &s.active()["open"];
        assert!(open.redacted && open.title.is_empty() && open.text.is_empty() && open.otp.is_none());
        assert_eq!((open.package.as_str(), open.app_label.as_str()), ("com.example.app", "App"));
        assert_eq!(s.active()["checked"].text, "content");
        assert_eq!(s.active()[&test].text, "content");
        assert_eq!(earlier(&s), ["checked, left"]);
    }

    #[test]
    fn reading_again_brings_back_what_need_not_be_hidden() {
        let mut s = AlertShelf::default();
        s.keep(alert("chat", 1, "content"), false);
        s.keep(alert("bank", 1, "content"), false);
        s.keep(alert("newer", 9, "second"), false);
        s.cover_unchecked();
        s.show_again(
            vec![
                alert("chat", 1, "content"),
                covered(&alert("bank", 1, "content")),
                alert("newer", 3, "first"),
                alert("unknown", 1, "content"),
            ],
            true,
        );
        assert_eq!(s.active()["chat"].text, "content");
        assert!(s.active()["bank"].redacted);
        assert!(s.active()["newer"].redacted, "an older version does not open it");
        assert!(!s.active().contains_key("unknown"));
        // Read under the switch: nothing is left to cover, and it may stay under Earlier.
        s.retire("chat", 5);
        assert_eq!(s.cover_unchecked(), ["newer"]);
        assert_eq!(earlier(&s), ["chat"]);
    }

    /// Switched off: the phone's list opens the rows again, and they count as not checked.
    #[test]
    fn showing_again_opens_the_rows_and_marks_them() {
        let mut s = AlertShelf::default();
        s.keep(covered(&alert("bank", 1, "")), true);
        s.show_again(vec![alert("bank", 1, "content")], false);
        assert_eq!(s.active()["bank"].text, "content");
        assert_eq!(s.cover_unchecked(), ["bank"]);
    }

    #[test]
    fn earlier_is_capped_newest_first_and_unique() {
        let mut s = AlertShelf::default();
        for n in 0..(MAX_HISTORY + 5) {
            let key = format!("k{n}");
            s.keep(alert(&key, 0, "x"), true);
            s.retire(&key, n as i64);
        }
        assert_eq!(s.earlier().len(), MAX_HISTORY);
        assert_eq!(earlier(&s).first(), Some(&"k104"));
        s.keep(alert("k50", 0, "x"), true);
        s.retire("k50", 999);
        assert_eq!(s.earlier().len(), MAX_HISTORY);
        assert_eq!(earlier(&s).iter().filter(|k| **k == "k50").count(), 1);
        assert_eq!(s.earlier().front().map(|e| e.removed_ms), Some(999));
    }
}
