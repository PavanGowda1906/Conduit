//! Where the phone's sound plays: the choice, and what it takes to follow it. Pure; the same rules and the
//! same cases as the Mac app's `PhoneSound`.

use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Output {
    #[default]
    Phone,
    Computer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    None,
    Start,
    Stop,
}

/// What goes on at the moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Now {
    /// The sound stream runs or is starting.
    pub streaming: bool,
    /// A phone window was opened with its own sound, which has it on this computer anyway.
    pub carried: bool,
    /// A phone window is open that leaves its sound to the stream.
    pub wanted: bool,
    /// adb reaches the phone.
    pub reachable: bool,
}

/// Until the next try, after each end in a row.
const PAUSES: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(3), Duration::from_secs(6)];
/// A stream that ran this long was a good one.
const GOOD_RUN: Duration = Duration::from_secs(10);
/// After a longer absence the sound stays on the phone: it may be somewhere else by then.
const LONGEST_ABSENCE: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, Default)]
pub struct PhoneSound {
    choice: Output,
    /// The phone was chosen beside open windows: holds until they are closed.
    declined: bool,
    ends_in_a_row: usize,
    not_before: Option<Instant>,
    gone_since: Option<Instant>,
}

impl PhoneSound {
    pub fn choose(&mut self, output: Output) {
        *self = PhoneSound { choice: output, declined: output == Output::Phone, ..PhoneSound::default() };
    }

    pub fn output(&self, now: Now) -> Output {
        if now.carried || self.has_its_own_stream(now) {
            Output::Computer
        } else {
            Output::Phone
        }
    }

    /// The stream plays the sound here, or will once no window carries it.
    pub fn has_its_own_stream(&self, now: Now) -> bool {
        self.choice == Output::Computer || (now.wanted && !self.declined)
    }

    pub fn step(&mut self, now: Now, at: Instant) -> Step {
        if !now.wanted {
            self.declined = false;
        }
        if self.output(now) == Output::Phone || now.carried {
            return if now.streaming { Step::Stop } else { Step::None };
        }
        if now.streaming {
            self.gone_since = None;
            return Step::None;
        }
        if !now.reachable {
            self.gone_since.get_or_insert(at);
            return Step::None;
        }
        if self.gone_since.is_some_and(|gone| at.saturating_duration_since(gone) > LONGEST_ABSENCE) {
            self.choose(Output::Phone);
            return Step::None;
        }
        self.gone_since = None;
        if self.not_before.is_none_or(|t| at >= t) {
            Step::Start
        } else {
            Step::None
        }
    }

    /// The stream ended by itself. How long until the next try; `None` when that makes no sense any more.
    pub fn ended(&mut self, ran: Duration, at: Instant) -> Option<Duration> {
        if ran >= GOOD_RUN {
            self.ends_in_a_row = 0;
        }
        let Some(&pause) = PAUSES.get(self.ends_in_a_row) else {
            self.choose(Output::Phone);
            return None;
        };
        self.ends_in_a_row += 1;
        self.not_before = Some(at + pause);
        Some(pause)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHORT: Duration = Duration::from_millis(500);

    fn now() -> Now {
        Now { reachable: true, ..Now::default() }
    }
    fn streaming() -> Now {
        Now { streaming: true, ..now() }
    }
    fn carried() -> Now {
        Now { carried: true, ..now() }
    }
    fn wanted() -> Now {
        Now { wanted: true, ..now() }
    }
    fn gone() -> Now {
        Now::default()
    }
    fn on_computer() -> PhoneSound {
        let mut s = PhoneSound::default();
        s.choose(Output::Computer);
        s
    }
    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn stays_on_the_phone_until_the_computer_is_chosen() {
        let start = Instant::now();
        let mut s = PhoneSound::default();
        assert_eq!(s.output(now()), Output::Phone);
        assert_eq!(s.step(now(), start), Step::None);
        s.choose(Output::Computer);
        assert_eq!(s.output(now()), Output::Computer);
        assert_eq!(s.step(now(), start), Step::Start);
        assert_eq!(s.step(streaming(), start), Step::None);
        s.choose(Output::Phone);
        assert_eq!(s.step(streaming(), start), Step::Stop);
        assert_eq!(s.step(now(), start), Step::None);
    }

    // A mirror that was opened with its own sound: never two streams, or everything is heard twice.
    #[test]
    fn a_window_with_its_own_sound_is_not_doubled() {
        let start = Instant::now();
        let mut s = PhoneSound::default();
        assert_eq!(s.output(carried()), Output::Computer);
        assert_eq!(s.step(carried(), start), Step::None);
        s.choose(Output::Computer);
        assert_eq!(s.step(carried(), start), Step::None);
        assert_eq!(s.step(Now { streaming: true, ..carried() }, start), Step::Stop);
        // The window closed.
        assert_eq!(s.step(now(), start), Step::Start);
    }

    // Over Wi-Fi a window opens without sound, and the stream plays it for as long as the window is open.
    #[test]
    fn a_window_that_needs_the_stream_has_it_until_it_closes() {
        let start = Instant::now();
        let mut s = PhoneSound::default();
        assert_eq!(s.output(wanted()), Output::Computer);
        assert_eq!(s.step(wanted(), start), Step::Start);
        assert_eq!(s.step(Now { streaming: true, ..wanted() }, start), Step::None);
        assert_eq!(s.step(streaming(), start + secs(60)), Step::Stop);
        assert_eq!(s.output(now()), Output::Phone);
    }

    #[test]
    fn the_phone_can_be_chosen_beside_an_open_window() {
        let start = Instant::now();
        let mut s = PhoneSound::default();
        s.choose(Output::Phone);
        assert_eq!(s.output(wanted()), Output::Phone);
        assert_eq!(s.step(Now { streaming: true, ..wanted() }, start), Step::Stop);
        assert_eq!(s.step(wanted(), start + secs(1)), Step::None);
        s.choose(Output::Computer);
        assert_eq!(s.step(wanted(), start + secs(2)), Step::Start);
        // Only for the windows open now: the next one brings its sound again.
        s.choose(Output::Phone);
        assert_eq!(s.step(now(), start + secs(3)), Step::None);
        assert_eq!(s.step(wanted(), start + secs(4)), Step::Start);
    }

    // A recording plays its own sound; one more window beside it must not.
    #[test]
    fn a_recording_beside_the_stream_does_not_open_the_next_window_with_sound() {
        assert!(on_computer().has_its_own_stream(carried()));
        assert!(PhoneSound::default().has_its_own_stream(Now { wanted: true, ..carried() }));
        assert!(!PhoneSound::default().has_its_own_stream(carried()));
        assert!(!PhoneSound::default().has_its_own_stream(now()));
    }

    #[test]
    fn the_computer_stays_chosen_when_the_window_closes() {
        let start = Instant::now();
        let mut s = on_computer();
        assert_eq!(s.step(Now { streaming: true, ..wanted() }, start), Step::None);
        assert_eq!(s.step(streaming(), start + secs(1)), Step::None);
    }

    #[test]
    fn a_stream_that_keeps_failing_beside_a_window_leaves_the_sound_on_the_phone() {
        let start = Instant::now();
        let mut s = PhoneSound::default();
        for i in 0..4 {
            s.ended(Duration::ZERO, start + secs(i));
        }
        assert_eq!(s.output(wanted()), Output::Phone);
        assert_eq!(s.step(wanted(), start + secs(60)), Step::None);
    }

    #[test]
    fn a_stream_that_ends_is_tried_again_a_few_times() {
        let start = Instant::now();
        let mut s = on_computer();
        assert_eq!(s.ended(SHORT, start), Some(secs(1)));
        assert_eq!(s.step(now(), start), Step::None);
        assert_eq!(s.step(now(), start + secs(1)), Step::Start);
        assert_eq!(s.ended(SHORT, start + secs(2)), Some(secs(3)));
        assert_eq!(s.ended(SHORT, start + secs(6)), Some(secs(6)));
        assert_eq!(s.ended(SHORT, start + secs(13)), None);
        assert_eq!(s.output(now()), Output::Phone);
        assert_eq!(s.step(now(), start + secs(60)), Step::None);
    }

    #[test]
    fn a_stream_that_played_for_a_while_starts_the_count_anew() {
        let start = Instant::now();
        let mut s = on_computer();
        assert_eq!(s.ended(SHORT, start), Some(secs(1)));
        assert_eq!(s.ended(SHORT, start + secs(2)), Some(secs(3)));
        assert_eq!(s.ended(secs(600), start + secs(610)), Some(secs(1)));
    }

    #[test]
    fn a_new_choice_starts_the_count_anew() {
        let start = Instant::now();
        let mut s = on_computer();
        for i in 0..4 {
            s.ended(Duration::ZERO, start + secs(i));
        }
        s.choose(Output::Computer);
        assert_eq!(s.step(now(), start + secs(5)), Step::Start);
        assert_eq!(s.ended(Duration::ZERO, start + secs(6)), Some(secs(1)));
    }

    // Music must not jump to the computer when the phone comes home hours later.
    #[test]
    fn a_short_drop_is_bridged_and_a_long_one_is_not() {
        let start = Instant::now();
        let mut s = on_computer();
        assert_eq!(s.step(gone(), start), Step::None);
        assert_eq!(s.step(gone(), start + secs(50)), Step::None);
        assert_eq!(s.step(now(), start + secs(90)), Step::Start);

        assert_eq!(s.step(gone(), start + secs(200)), Step::None);
        assert_eq!(s.step(now(), start + secs(200 + 121)), Step::None);
        assert_eq!(s.output(now()), Output::Phone);
    }
}
