//! What the playing app offers and where Now Playing puts it: the rules of the Mac's
//! `Helpers/PlayerControls.swift`, tested with the same cases. Times are milliseconds of one monotonic clock.

use conduit_ffi::{PlayerButtonInfo, PlayerInfo, PlayerRating, PlayerRatingKind};

/// What the phone reported last, and when. It reports the position on a change only; in between it is worked
/// out here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playing {
    pub info: PlayerInfo,
    /// When `info.position_ms` was true.
    pub at: i64,
}

impl Playing {
    pub fn position(&self, now: i64) -> i64 {
        let i = &self.info;
        let moved = if i.is_advancing { (now - self.at).max(0).saturating_mul(i.speed_milli.into()) / 1000 } else { 0 };
        let ms = i.position_ms.saturating_add(moved);
        (if i.duration_ms > 0 { ms.min(i.duration_ms) } else { ms }).max(0)
    }

    /// `0.0..=1.0`, `None` without a known length.
    pub fn fraction(&self, now: i64) -> Option<f64> {
        (self.info.duration_ms > 0).then(|| self.position(now) as f64 / self.info.duration_ms as f64)
    }

    /// How long until the shown second changes; `None` while the position stands still.
    pub fn next_second_in(&self, now: i64) -> Option<u64> {
        let i = &self.info;
        let position = self.position(now);
        if !i.is_advancing || i.speed_milli == 0 || (i.duration_ms > 0 && position >= i.duration_ms) {
            return None;
        }
        // A little late rather than a moment too early, when the second has not changed yet.
        let wait = (1000 - position % 1000) * 1000 / i64::from(i.speed_milli) + 10;
        Some((wait + (self.at - now).max(0)).unsigned_abs())
    }

    /// Where a skip of some seconds lands. Forward stops a second before the end, so that a skip never jumps to
    /// the next track by surprise.
    pub fn skip_target(&self, seconds: i64, now: i64) -> i64 {
        let from = self.position(now);
        let target = (from + seconds * 1000).max(0);
        if self.info.duration_ms > 0 && seconds > 0 {
            target.min(self.info.duration_ms - 1000).max(from)
        } else {
            target
        }
    }
}

/// `0:17`, `4:21`, `1:02:03`.
pub fn time_text(ms: i64) -> String {
    crate::design::widgets::media::format_time(ms.max(0).unsigned_abs())
}

pub const SPEEDS: [u32; 6] = [500, 750, 1000, 1250, 1500, 2000];

/// `1×`, `1.25×`.
pub fn speed_label(milli: u32) -> String {
    format!("{}×", f64::from((milli + 5) / 10) / 100.0)
}

/// A click shows at once. It stays when the phone reports the same, and is taken back when the phone refuses it or
/// the app ignores it.
#[derive(Default)]
pub struct Optimism {
    confirmed: Option<Playing>,
    pending: Vec<Pending>,
    last_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Seek(i64),
    Rate(PlayerRating),
    Speed(u32),
    Volume(u16),
}

struct Pending {
    id: u64,
    change: Change,
    at: i64,
}

impl Optimism {
    /// How long a click may wait for the phone to agree.
    pub const PATIENCE: i64 = 2_000;
    /// Apps settle on the nearest frame or chunk.
    const SEEK_TOLERANCE: i64 = 2_500;

    /// What to show now.
    pub fn shown(&self) -> Option<Playing> {
        let mut p = self.confirmed.clone()?;
        for click in &self.pending {
            click.apply(&mut p);
        }
        Some(p)
    }

    /// When [`Optimism::expire`] has something to take back.
    pub fn next_expiry(&self) -> Option<i64> {
        self.pending.iter().map(|p| p.at + Self::PATIENCE).min()
    }

    /// Returns the click's id for [`Optimism::refused`]; `None` when nothing plays.
    pub fn expect(&mut self, change: Change, now: i64) -> Option<u64> {
        self.confirmed.as_ref()?;
        self.last_id += 1;
        self.pending.retain(|p| std::mem::discriminant(&p.change) != std::mem::discriminant(&change));
        self.pending.push(Pending { id: self.last_id, change, at: now });
        Some(self.last_id)
    }

    pub fn receive(&mut self, playing: Option<Playing>, now: i64) {
        let package = |p: &Option<Playing>| p.as_ref().map(|p| p.info.package.clone());
        if package(&playing) != package(&self.confirmed) {
            self.pending.clear();
        }
        if let Some(p) = &playing {
            self.pending.retain(|click| !click.agrees(p, now));
        }
        self.confirmed = playing;
        self.expire(now);
    }

    pub fn refused(&mut self, id: u64) {
        self.pending.retain(|p| p.id != id);
    }

    pub fn expire(&mut self, now: i64) {
        self.pending.retain(|p| now < p.at + Self::PATIENCE);
    }

    /// A place in the old track means nothing in the new one.
    pub fn track_changed(&mut self) {
        self.pending.retain(|p| matches!(p.change, Change::Volume(_)));
    }
}

impl Pending {
    fn apply(&self, p: &mut Playing) {
        match self.change {
            Change::Seek(ms) => {
                p.info.position_ms = ms;
                p.at = self.at;
            }
            Change::Rate(r) => p.info.rating = r,
            Change::Speed(milli) => {
                // Up to the click the old speed counted.
                if p.at < self.at {
                    p.info.position_ms = p.position(self.at);
                    p.at = self.at;
                }
                p.info.speed_milli = milli;
            }
            Change::Volume(level) => p.info.volume = level,
        }
    }

    fn agrees(&self, p: &Playing, now: i64) -> bool {
        match self.change {
            Change::Seek(_) => {
                let mut expected = p.clone();
                self.apply(&mut expected);
                (expected.position(now) - p.position(now)).abs() <= Optimism::SEEK_TOLERANCE
            }
            Change::Rate(r) => p.info.rating == r,
            Change::Speed(milli) => p.info.speed_milli.abs_diff(milli) < 10,
            Change::Volume(level) => p.info.volume == level,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Back,
    Forward,
    Speed,
    Heart,
    ThumbUp,
    ThumbDown,
    /// A button the app adds itself (like, shuffle, repeat, ...).
    Own(PlayerButtonInfo),
}

impl Item {
    /// Stays the same when the app gives its button a new label and icon (repeat off, repeat all).
    pub fn id(&self) -> String {
        match self {
            Item::Own(b) => format!("own:{}", b.id),
            other => format!("{other:?}"),
        }
    }
}

/// Which button goes where. Previous, play and next are always there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Slots {
    /// Beside previous and next on the tall card, as on the phone's own card.
    pub left: Option<Item>,
    pub right: Option<Item>,
    /// The wide card's second group, or the tall card's second line.
    pub row: Vec<Item>,
    /// What the tall card has no room for.
    pub menu: Vec<Item>,
}

impl Slots {
    /// How many the narrowest tall card holds in one line.
    pub const TALL_ROW: usize = 6;

    pub fn new(info: Option<&PlayerInfo>, tall: bool) -> Slots {
        let Some(i) = info else { return Slots::default() };
        let skips = if i.can_seek { vec![Item::Back, Item::Forward] } else { Vec::new() };
        let speed = i.can_set_speed.then_some(Item::Speed);
        // An app with buttons of its own has like among them if it wants one, and the phone's card shows no other.
        // Ours beside them would be a second pair.
        let own: Vec<Item> = if i.buttons.is_empty() {
            match i.rating_kind {
                PlayerRatingKind::None => Vec::new(),
                PlayerRatingKind::Heart => vec![Item::Heart],
                PlayerRatingKind::Thumbs => vec![Item::ThumbUp, Item::ThumbDown],
            }
        } else {
            i.buttons.iter().cloned().map(Item::Own).collect()
        };
        if !tall {
            return Slots { row: skips.into_iter().chain(own).chain(speed).collect(), ..Slots::default() };
        }
        // Always a pair, so play stays in the middle.
        let (beside, mut row): (Vec<Item>, Vec<Item>) = if own.len() >= 2 {
            let mut own = own.into_iter();
            (own.by_ref().take(2).collect(), skips.into_iter().chain(speed).chain(own).collect())
        } else {
            (skips, own.into_iter().chain(speed).collect())
        };
        let menu = if row.len() > Self::TALL_ROW { row.split_off(Self::TALL_ROW - 1) } else { Vec::new() };
        let mut beside = beside.into_iter();
        Slots { left: beside.next(), right: beside.next(), row, menu }
    }
}

/// What to say instead of sending a click the app would get wrong. SimpMusic 2.9.0 passes Repeat from outside to
/// its inner player only: the song loops from then on while the app, and so its button, still says "off".
pub fn refusal(button: &str, package: &str) -> Option<&'static str> {
    (package == "com.maxrave.simpmusic" && button == "repeat")
        .then_some("SimpMusic only changes Repeat inside its own app")
}

#[cfg(test)]
mod tests {
    //! The cases of `PlayerControlsTests.swift`.
    use super::*;

    const START: i64 = 1_000_000;

    pub fn info() -> PlayerInfo {
        PlayerInfo {
            available: true,
            package: "app".into(),
            is_advancing: true,
            position_ms: 17_000,
            duration_ms: 261_000,
            speed_milli: 1000,
            can_seek: true,
            can_set_speed: false,
            rating_kind: PlayerRatingKind::None,
            rating: PlayerRating::None,
            volume: 0,
            volume_max: 0,
            buttons: Vec::new(),
        }
    }

    fn with(change: impl FnOnce(&mut PlayerInfo)) -> Playing {
        let mut i = info();
        change(&mut i);
        Playing { info: i, at: START }
    }

    fn state() -> Playing {
        with(|_| {})
    }

    fn at(mut p: Playing, at: i64) -> Playing {
        p.at = at;
        p
    }

    fn buttons(n: u32) -> Vec<PlayerButtonInfo> {
        (0..n).map(|i| PlayerButtonInfo { id: format!("b{i}"), label: format!("B{i}"), icon: i }).collect()
    }

    fn own(n: std::ops::Range<usize>) -> Vec<Item> {
        buttons(9)[n].iter().cloned().map(Item::Own).collect()
    }

    #[test]
    fn the_position_moves_on_by_itself() {
        assert_eq!(state().position(START), 17_000);
        assert_eq!(state().position(START + 10_000), 27_000);
        assert_eq!(with(|i| i.speed_milli = 1500).position(START + 10_000), 32_000);
        assert_eq!(with(|i| i.is_advancing = false).position(START + 10_000), 17_000);
        assert_eq!(state().position(START + 9_999_000), 261_000);
        assert_eq!(state().position(START - 60_000), 17_000);
    }

    #[test]
    fn a_live_stream_has_no_length() {
        let live = with(|i| i.duration_ms = -1);
        assert_eq!(live.position(START + 3_600_000), 3_617_000);
        assert_eq!(live.fraction(START), None);
        assert_eq!(with(|i| i.duration_ms = 0).fraction(START), None);
        assert_eq!(with(|i| i.position_ms = 130_500).fraction(START), Some(0.5));
    }

    #[test]
    fn times_read_as_people_write_them() {
        for (ms, text) in
            [(0, "0:00"), (999, "0:00"), (17_963, "0:17"), (261_000, "4:21"), (3_599_999, "59:59"), (3_723_000, "1:02:03"), (-5, "0:00")]
        {
            assert_eq!(time_text(ms), text);
        }
    }

    #[test]
    fn woken_once_per_second_and_not_while_nothing_moves() {
        let s = with(|i| (i.position_ms, i.speed_milli) = (17_400, 1500));
        let (mut now, mut seen) = (START, Vec::new());
        for _ in 0..5 {
            now += i64::try_from(s.next_second_in(now).unwrap()).unwrap();
            seen.push(time_text(s.position(now)));
        }
        assert_eq!(seen, ["0:18", "0:19", "0:20", "0:21", "0:22"]);
        assert_eq!(with(|i| i.is_advancing = false).next_second_in(START), None);
        assert_eq!(state().next_second_in(START + 9_999_000), None);
    }

    #[test]
    fn skips_stay_inside_the_track() {
        assert_eq!(state().skip_target(-10, START), 7_000);
        assert_eq!(with(|i| i.position_ms = 4_000).skip_target(-10, START), 0);
        assert_eq!(with(|i| i.position_ms = 255_000).skip_target(10, START), 260_000);
        assert_eq!(with(|i| i.duration_ms = -1).skip_target(10, START), 27_000);
    }

    #[test]
    fn a_click_stays_when_the_phone_agrees() {
        let mut o = Optimism::default();
        o.receive(Some(with(|i| i.rating_kind = PlayerRatingKind::Heart)), START);
        o.expect(Change::Rate(PlayerRating::Up), START + 1000);
        assert_eq!(o.shown().unwrap().info.rating, PlayerRating::Up);
        let liked = with(|i| (i.rating_kind, i.rating) = (PlayerRatingKind::Heart, PlayerRating::Up));
        o.receive(Some(at(liked, START + 1200)), START + 1200);
        assert_eq!(o.next_expiry(), None);
        assert_eq!(o.shown().unwrap().info.rating, PlayerRating::Up);
    }

    #[test]
    fn an_older_state_in_between_does_not_flicker_back() {
        let mut o = Optimism::default();
        o.receive(Some(state()), START);
        o.expect(Change::Seek(120_000), START + 1000);
        assert_eq!(o.shown().unwrap().position(START + 2000), 121_000);
        // Buffering at the old place.
        let buffering = with(|i| (i.is_advancing, i.position_ms) = (false, 18_000));
        o.receive(Some(at(buffering, START + 1100)), START + 1100);
        assert_eq!(o.shown().unwrap().position(START + 1100), 120_000);
        o.receive(Some(at(with(|i| i.position_ms = 120_050), START + 1400)), START + 1400);
        assert_eq!(o.next_expiry(), None);
        assert_eq!(o.shown().unwrap().position(START + 1400), 120_050);
    }

    #[test]
    fn an_ignored_click_is_taken_back_after_two_seconds() {
        let mut o = Optimism::default();
        o.receive(Some(state()), START);
        o.expect(Change::Speed(2000), START);
        assert_eq!(o.next_expiry(), Some(START + 2000));
        o.expire(START + 1000);
        assert_eq!(o.shown().unwrap().info.speed_milli, 2000);
        o.expire(START + 2000);
        assert_eq!(o.shown().unwrap().info.speed_milli, 1000);
        assert_eq!(o.next_expiry(), None);
    }

    #[test]
    fn a_refused_click_goes_a_newer_one_stays() {
        let mut o = Optimism::default();
        o.receive(Some(with(|i| (i.volume, i.volume_max) = (3, 15))), START);
        let first = o.expect(Change::Volume(5), START).unwrap();
        let second = o.expect(Change::Volume(9), START + 100).unwrap();
        o.refused(first);
        assert_eq!(o.shown().unwrap().info.volume, 9);
        o.refused(second);
        assert_eq!(o.shown().unwrap().info.volume, 3);
    }

    #[test]
    fn a_new_track_or_another_app_starts_clean() {
        let mut o = Optimism::default();
        o.receive(Some(state()), START);
        o.expect(Change::Seek(200_000), START);
        o.track_changed();
        assert_eq!(o.shown().unwrap().position(START), 17_000);
        o.expect(Change::Seek(200_000), START);
        o.receive(Some(with(|i| (i.package, i.position_ms) = ("other".into(), 0))), START);
        assert_eq!(o.shown().unwrap().position(START), 0);
        o.receive(None, START);
        assert_eq!(o.shown(), None);
        assert_eq!(o.expect(Change::Rate(PlayerRating::Up), START), None);
    }

    #[test]
    fn a_new_speed_counts_from_the_click_on() {
        let mut o = Optimism::default();
        o.receive(Some(state()), START);
        o.expect(Change::Speed(2000), START + 10_000);
        assert_eq!(o.shown().unwrap().position(START + 10_000), 27_000);
        assert_eq!(o.shown().unwrap().position(START + 11_000), 29_000);
    }

    fn slots(tall: bool, change: impl FnOnce(&mut PlayerInfo)) -> Slots {
        Slots::new(Some(&with(change).info), tall)
    }

    #[test]
    fn an_older_phone_app_keeps_the_three_buttons() {
        assert_eq!(Slots::new(None, true), Slots::default());
        assert_eq!(Slots::new(None, false), Slots::default());
    }

    #[test]
    fn the_tall_card_is_like_the_phones() {
        let s = slots(true, |i| (i.buttons, i.can_set_speed) = (buttons(4), true));
        assert_eq!([s.left.unwrap(), s.right.unwrap()].to_vec(), own(0..2));
        assert_eq!(s.row, [vec![Item::Back, Item::Forward, Item::Speed], own(2..4)].concat());
        assert!(s.menu.is_empty());
        // Without own buttons the ten-second skips take their place.
        let video = slots(true, |_| {});
        assert_eq!((video.left, video.right), (Some(Item::Back), Some(Item::Forward)));
        assert!(video.row.is_empty());
        let thumbs = slots(true, |i| i.rating_kind = PlayerRatingKind::Thumbs);
        assert_eq!((thumbs.left, thumbs.right), (Some(Item::ThumbUp), Some(Item::ThumbDown)));
        assert_eq!(thumbs.row, [Item::Back, Item::Forward]);
        // One lone button does not leave the big ones off centre.
        let heart = slots(true, |i| i.rating_kind = PlayerRatingKind::Heart);
        assert_eq!((heart.left, heart.right), (Some(Item::Back), Some(Item::Forward)));
        assert_eq!(heart.row, [Item::Heart]);
    }

    /// YouTube Music has Like and Dislike of its own, takes a rating as well, and reports "disliked" for a song
    /// nobody rated.
    #[test]
    fn own_buttons_replace_the_rating() {
        for kind in [PlayerRatingKind::Thumbs, PlayerRatingKind::Heart] {
            let rated = |i: &mut PlayerInfo| (i.rating_kind, i.rating, i.buttons) = (kind, PlayerRating::Down, buttons(4));
            let skips = vec![Item::Back, Item::Forward];
            assert_eq!(slots(false, rated).row, [skips.clone(), own(0..4)].concat());
            let tall = slots(true, rated);
            assert_eq!([tall.left.unwrap(), tall.right.unwrap()].to_vec(), own(0..2));
            assert_eq!(tall.row, [skips, own(2..4)].concat());
        }
    }

    #[test]
    fn what_does_not_fit_goes_into_a_menu() {
        let s = slots(true, |i| (i.buttons, i.can_set_speed) = (buttons(6), true));
        assert!(s.row.len() + usize::from(!s.menu.is_empty()) <= Slots::TALL_ROW);
        assert_ne!(s.menu.len(), 1);
        let mut ids: Vec<String> =
            s.left.iter().chain(&s.right).chain(&s.row).chain(&s.menu).map(Item::id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 9);
    }

    #[test]
    fn the_wide_card_has_room_for_everything() {
        let s = slots(false, |i| (i.buttons, i.can_set_speed) = (buttons(6), true));
        assert_eq!((s.left, s.right, s.menu.len()), (None, None, 0));
        assert_eq!(s.row, [vec![Item::Back, Item::Forward], own(0..6), vec![Item::Speed]].concat());
        assert!(slots(false, |i| i.can_seek = false).row.is_empty());
    }

    #[test]
    fn a_toggled_button_stays_the_same_button() {
        let b = |id: &str, label: &str, icon| Item::Own(PlayerButtonInfo { id: id.into(), label: label.into(), icon });
        assert_eq!(b("REPEAT", "Repeat off", 1).id(), b("REPEAT", "Repeat all", 2).id());
        // An app may name its button like one of ours.
        assert_ne!(b("Heart", "", 0).id(), Item::Heart.id());
    }

    #[test]
    fn speeds_are_short() {
        for (milli, text) in [(1000, "1×"), (1250, "1.25×"), (500, "0.5×"), (1100, "1.1×"), (2000, "2×"), (1249, "1.25×")] {
            assert_eq!(speed_label(milli), text);
        }
    }

    #[test]
    fn a_known_fault_is_said_instead_of_done() {
        assert!(refusal("repeat", "com.maxrave.simpmusic").is_some());
        assert!(refusal("repeat", "com.spotify.music").is_none());
        assert!(refusal("shuffle", "com.maxrave.simpmusic").is_none());
    }
}
