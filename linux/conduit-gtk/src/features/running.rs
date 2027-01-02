//! What runs on the phone: a download, a timer, the way home (`RunningOnPhone.swift` says the same on the Mac).
//! Memory only; its words never go to a log.

use super::notifications;
use conduit_ffi::{LiveItemKind, NotificationItem};

pub const HEADING: &str = "Running on your phone";
/// On Home until "2 more" is clicked, and in the status icon's menu.
pub const MOST_SHOWN: usize = 3;

/// In the order they are listed: what one glances at most often comes first.
const ORDER: [LiveItemKind; 7] = [
    LiveItemKind::Navigation,
    LiveItemKind::Timer,
    LiveItemKind::Stopwatch,
    LiveItemKind::Workout,
    LiveItemKind::Progress,
    LiveItemKind::Location,
    LiveItemKind::Other,
];

#[derive(Clone, PartialEq, Eq)]
pub struct Running {
    pub key: String,
    pub package: String,
    pub app: String,
    /// Empty when the alert is hidden.
    title: String,
    text: String,
    kind: LiveItemKind,
    /// Whole percent; `None` without a bar, or when it is only under way.
    pub percent: Option<u16>,
    is_under_way: bool,
    /// To the second: the same timer told twice is the same timer.
    clock_s: Option<i64>,
    counts_down: bool,
    short: String,
    /// At most two, and none that wants words: that is for the Alerts page.
    pub buttons: Vec<(u8, String)>,
}

impl Running {
    pub fn of(item: &NotificationItem) -> Option<Running> {
        let live = item.live.as_ref()?;
        let actions = item.actions.iter().filter(|a| !item.redacted && !a.has_reply && !a.title.trim().is_empty());
        Some(Running {
            key: item.key.clone(),
            package: item.package.clone(),
            app: notifications::app_name(item).to_owned(),
            title: item.title.clone(),
            text: item.text.clone(),
            kind: live.kind,
            percent: live.permille.map(|p| p.min(1000) / 10),
            is_under_way: live.is_under_way,
            clock_s: live.clock_at_ms.map(|ms| ms.saturating_add(500).div_euclid(1000)),
            counts_down: live.counts_down,
            short: live.short.clone(),
            buttons: actions.take(2).map(|a| (a.index, a.title.clone())).collect(),
        })
    }

    /// The line's first words.
    pub fn name(&self) -> &str {
        if self.title.is_empty() { &self.app } else { &self.title }
    }

    /// Below them: the app first, unless it is the name already. Without what the right end of the line says anyway.
    pub fn detail(&self) -> String {
        let text = self.text.trim().replace('\n', " ");
        let is_number = text == self.short || self.percent.is_some_and(|p| text.replace(' ', "") == format!("{p}%"));
        let app = if self.title.is_empty() { "" } else { self.app.as_str() };
        [app, if is_number { "" } else { &text }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// The right end: its clock, the app's own few words, or how far it is. A bar for something that only goes on
    /// would look full or empty.
    pub fn value(&self, now_ms: i64) -> Option<String> {
        if let Some(at) = self.clock_s {
            let off = at.saturating_mul(1000).saturating_sub(now_ms);
            return Some(time_text(if self.counts_down { off } else { off.saturating_neg() }));
        }
        self.words()
    }

    /// `value` without a clock.
    fn words(&self) -> Option<String> {
        if !self.short.is_empty() {
            return Some(self.short.clone());
        }
        self.percent.map(|p| format!("{p}%")).or(self.is_under_way.then(|| "In progress".to_owned()))
    }

    /// How long until `value` changes by itself: nothing ticks without a clock, or once a timer is at its end.
    pub fn next_change_in(&self, now_ms: i64) -> Option<u64> {
        let off = self.clock_s?.saturating_mul(1000).saturating_sub(now_ms);
        if self.counts_down && off <= 0 {
            return None;
        }
        let part = off.rem_euclid(1000);
        // A timer's second changes just below the whole one.
        let wait = if self.counts_down { part + 1 } else if part == 0 { 1000 } else { part };
        u64::try_from(wait).ok()
    }

    /// In the status icon's menu, which can't tell that it is open: the time of day instead of a clock that ticks.
    /// `time` words a moment.
    pub fn menu_title(&self, time: impl Fn(i64) -> String) -> String {
        let name = crate::ui::alerts::short_name(self.name());
        let end = match self.clock_s {
            Some(at) => Some(format!("{} {}", if self.counts_down { "until" } else { "since" }, time(at.saturating_mul(1000)))),
            None => self.words(),
        };
        end.map_or(name.clone(), |e| format!("{name} · {e}"))
    }
}

/// What runs among `items`, in the same order as long as the same things run, however often they report.
pub fn list<'a>(items: impl Iterator<Item = &'a NotificationItem>) -> Vec<Running> {
    let mut all: Vec<Running> = items.filter_map(Running::of).collect();
    let place = |r: &Running| ORDER.iter().position(|k| *k == r.kind);
    all.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| a.key.cmp(&b.key)));
    all
}

/// The lines to show, and the words of the button beside the heading, if it is needed.
pub fn shown(all: &[Running], is_open: bool) -> (&[Running], Option<String>) {
    match all.len().checked_sub(MOST_SHOWN).filter(|n| *n > 0) {
        None => (all, None),
        Some(_) if is_open => (all, Some("Less".to_owned())),
        Some(n) => (&all[..MOST_SHOWN], Some(format!("{n} more"))),
    }
}

/// `1:05`, `1:02:05`; nothing below zero.
fn time_text(ms: i64) -> String {
    let s = ms.max(0) / 1000;
    let (h, m) = (s / 3600, s / 60 % 60);
    if h > 0 { format!("{h}:{m:02}:{:02}", s % 60) } else { format!("{m}:{:02}", s % 60) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use conduit_ffi::{LiveItem, NotificationActionItem};

    const NOW: i64 = 1_700_000_000_000;

    pub fn running(key: &str, title: &str, text: &str, live: LiveItem) -> NotificationItem {
        let mut item = notifications::sample_items(NOW).remove(0);
        item.key = key.into();
        item.app_label = "Files".into();
        item.title = title.into();
        item.text = text.into();
        item.otp = None;
        item.actions = Vec::new();
        item.live = Some(live);
        item
    }

    pub fn live(kind: LiveItemKind) -> LiveItem {
        LiveItem { kind, permille: None, is_under_way: false, clock_at_ms: None, counts_down: false, short: String::new() }
    }

    fn one(title: &str, text: &str, live: LiveItem) -> Running {
        Running::of(&running("k", title, text, live)).expect("it runs")
    }

    fn bar(permille: u16) -> LiveItem {
        LiveItem { permille: Some(permille), ..live(LiveItemKind::Progress) }
    }

    fn clock(kind: LiveItemKind, ms: i64, counts_down: bool) -> LiveItem {
        LiveItem { clock_at_ms: Some(NOW + ms), counts_down, ..live(kind) }
    }

    #[test]
    fn a_download_says_how_far_it_is_once() {
        let a = one("big.zip", "34 %", bar(340));
        assert_eq!((a.name(), a.detail().as_str(), a.value(NOW).as_deref()), ("big.zip", "Files", Some("34%")));
        assert_eq!(one("big.zip", "12 MB of 40 MB\nWi-Fi", bar(304)).detail(), "Files · 12 MB of 40 MB Wi-Fi");
        assert_eq!(one("x", "", bar(999)).percent, Some(99), "not done before it is");
        assert_eq!(one("x", "", bar(4000)).percent, Some(100));
        let goes_on = one("x", "", LiveItem { is_under_way: true, ..live(LiveItemKind::Progress) });
        assert_eq!((goes_on.value(NOW).as_deref(), goes_on.percent), (Some("In progress"), None));
        assert!(one("x", "", bar(340)) == one("x", "", bar(349)), "a step nobody sees changes nothing");
    }

    #[test]
    fn a_timer_counts_down_and_stops_at_its_end() {
        let t = one("Tea", "", clock(LiveItemKind::Timer, 65_000, true));
        assert_eq!(t.value(NOW).as_deref(), Some("1:05"));
        assert_eq!(t.value(NOW + 64_900).as_deref(), Some("0:00"));
        assert_eq!(t.value(NOW + 500_000).as_deref(), Some("0:00"));
        assert_eq!(t.next_change_in(NOW + 65_000), None);
        // Each waking shows another second, and none is left out.
        let (mut now, mut said) = (NOW, vec![t.value(NOW)]);
        while let Some(wait) = t.next_change_in(now) {
            now += wait as i64;
            assert_ne!(said.last(), Some(&t.value(now)));
            said.push(t.value(now));
            if said.len() == 5 {
                break;
            }
        }
        assert_eq!(said.last().cloned().flatten().as_deref(), Some("1:01"));
    }

    #[test]
    fn a_stopwatch_counts_up() {
        let w = one("Run", "", clock(LiveItemKind::Stopwatch, -3_725_000, false));
        assert_eq!(w.value(NOW).as_deref(), Some("1:02:05"));
        assert_eq!((w.next_change_in(NOW), w.next_change_in(NOW + 400)), (Some(1000), Some(600)));
        assert_eq!(w.value(NOW + 1000).as_deref(), Some("1:02:06"));
        assert!(w == one("Run", "", clock(LiveItemKind::Stopwatch, -3_725_200, false)), "told again some milliseconds later");
        assert_eq!(one("x", "", bar(5)).next_change_in(NOW), None);
    }

    #[test]
    fn a_hidden_one_shows_its_app_only() {
        let mut item = running("k", "", "", bar(500));
        item.redacted = true;
        item.actions = vec![NotificationActionItem { index: 0, title: "Cancel".into(), has_reply: false }];
        let r = Running::of(&item).expect("it runs");
        assert_eq!((r.name(), r.detail().as_str(), r.buttons.len()), ("Files", "", 0));
        assert_eq!(r.menu_title(|_| String::new()), "Files · 50%");
    }

    #[test]
    fn the_apps_own_words_come_before_the_percentage() {
        let way = one("Turn left", "300 m", LiveItem { short: "300 m".into(), kind: LiveItemKind::Navigation, ..bar(400) });
        assert_eq!((way.value(NOW).as_deref(), way.detail().as_str()), (Some("300 m"), "Files"));
    }

    #[test]
    fn the_menu_names_the_time_of_day() {
        let time = |ms: i64| format!("@{}", (ms - NOW) / 1000);
        assert_eq!(one("Tea", "", clock(LiveItemKind::Timer, 60_000, true)).menu_title(time), "Tea · until @60");
        assert_eq!(one("Run", "", clock(LiveItemKind::Stopwatch, -60_000, false)).menu_title(time), "Run · since @-60");
        assert_eq!(one(&"x".repeat(60), "", live(LiveItemKind::Other)).menu_title(time).chars().count(), 22);
    }

    #[test]
    fn the_order_stays_whatever_reports_last() {
        let items = [
            running("b", "", "", bar(1)),
            running("a", "", "", bar(1)),
            running("z", "", "", live(LiveItemKind::Timer)),
            running("c", "", "", live(LiveItemKind::Navigation)),
        ];
        let keys = |l: Vec<Running>| l.into_iter().map(|r| r.key).collect::<Vec<_>>();
        assert_eq!(keys(list(items.iter())), ["c", "z", "a", "b"]);
        assert_eq!(keys(list(items.iter().rev())), ["c", "z", "a", "b"]);
    }

    #[test]
    fn the_rest_is_one_click_away() {
        let all: Vec<Running> = ["a", "b", "c", "d", "e"].iter().map(|t| one(t, "", bar(1))).collect();
        let what = |n, open| { let (l, b) = shown(&all[..n], open); (l.len(), b) };
        assert_eq!([what(0, false), what(3, false), what(3, true)], [(0, None), (3, None), (3, None)]);
        assert_eq!([what(5, false), what(5, true)], [(3, Some("2 more".to_owned())), (5, Some("Less".to_owned()))]);
    }

    #[test]
    fn at_most_two_buttons_that_say_something() {
        let mut item = running("k", "x", "", bar(1));
        let action = |index, title: &str, has_reply| NotificationActionItem { index, title: title.into(), has_reply };
        item.actions = vec![action(0, "Pause", false), action(1, " ", false), action(2, "Answer", true), action(3, "Cancel", false), action(4, "Share", false)];
        assert_eq!(Running::of(&item).expect("it runs").buttons, [(0, "Pause".to_owned()), (3, "Cancel".to_owned())]);
    }
}
