//! The phone's own panel while a mirror runs: what was asked for, what the phone confirmed, and what
//! to do next (port of Helpers/PanelPower.swift). Pure; the app's `mirror::panel` carries it out.
//!
//! Measured on the V2437 (Android 16): after scrcpy turns the panel off, its "on" and its exit
//! cleanup report success but the glass stays black, and nothing readable over adb tells the two
//! apart. Only [`crate::shell::light_screen`] lights it. So "off" counts once scrcpy's server reports
//! it, and "on" only once the relight has run.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    On,
    TurningOff,
    Off,
    TurningOn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The shortcut, the page's switch or a menu item.
    Request { off: bool },
    /// scrcpy's server said it switched the panel, whoever asked.
    Reported { on: bool },
    /// The phone's glass was double-tapped, which only lit glass reports. The phone may have lit it by
    /// itself (its power button), which scrcpy does not say.
    DoubleTapped,
    ConfirmationTimedOut { token: u32 },
    Relit(bool),
    SessionStarted,
    SessionEnded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Record that the panel is dark, so a crash or a lost link still gets it lit later.
    RememberDark,
    Signal { on: bool },
    AwaitConfirmation { token: u32 },
    /// Light the panel (or wake the phone), forget the record, then answer with [`Event::Relit`].
    Relight,
    Announce(Outcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    TurnedOff,
    TurnedOn,
    OffFailed,
    OnFailed,
}

impl Outcome {
    /// For the user: what happened, and what to know about it.
    pub fn words(self) -> (&'static str, &'static str) {
        match self {
            Outcome::TurnedOff => (
                "Phone screen off",
                "Mirroring keeps streaming and the phone stays unlocked. Press again to turn it back on.",
            ),
            Outcome::TurnedOn => ("Phone screen on", ""),
            Outcome::OffFailed => ("Could not turn the phone screen off", "The phone did not confirm it. Try again."),
            Outcome::OnFailed => {
                ("Could not turn the phone screen on", "The phone did not answer. Press again to retry.")
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelPower {
    phase: Phase,
    /// Asked for while a change was still running; acted on when it settles.
    queued_off: Option<bool>,
    token: u32,
    retried: bool,
    /// The user asked for this "on", so its result is shown.
    announces_on: bool,
    ended: bool,
}

impl PanelPower {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Where the panel is heading, which is what a toggle flips and the UI shows.
    pub fn is_off(&self) -> bool {
        self.queued_off.unwrap_or(matches!(self.phase, Phase::Off | Phase::TurningOff))
    }

    #[must_use]
    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        match event {
            Event::Request { off } => self.request(off),
            Event::DoubleTapped => {
                if self.phase == Phase::Off {
                    self.phase = Phase::On;
                }
                self.request(true)
            }
            Event::Reported { on } => self.reported(on),
            Event::ConfirmationTimedOut { token } => self.timed_out(token),
            Event::Relit(ok) => self.relit(ok),
            Event::SessionStarted => {
                self.ended = false;
                vec![]
            }
            Event::SessionEnded => {
                self.ended = true;
                self.queued_off = None;
                self.announces_on = false;
                // Even when it should be lit: the phone may be asleep, or darkened without a report.
                if self.phase == Phase::TurningOn {
                    return vec![];
                }
                self.phase = Phase::TurningOn;
                vec![Effect::Relight]
            }
        }
    }

    fn request(&mut self, off: bool) -> Vec<Effect> {
        match self.phase {
            Phase::On if off => return self.turn_off(),
            Phase::Off if !off => return self.turn_on(),
            Phase::On | Phase::Off => {}
            Phase::TurningOff => self.queued_off = (!off).then_some(false),
            Phase::TurningOn => self.queued_off = off.then_some(true),
        }
        vec![]
    }

    fn reported(&mut self, on: bool) -> Vec<Effect> {
        match (self.phase, on) {
            (Phase::On, false) => {
                self.phase = Phase::Off;
                vec![Effect::RememberDark]
            }
            (Phase::TurningOff, false) => {
                self.phase = Phase::Off;
                if self.queued_off == Some(false) {
                    self.queued_off = None;
                    return self.turn_on();
                }
                vec![Effect::Announce(Outcome::TurnedOff)]
            }
            (Phase::TurningOn, false) => {
                if !self.ended {
                    self.queued_off = Some(true);
                }
                vec![]
            }
            (Phase::Off, true) => {
                self.phase = Phase::TurningOn;
                self.announces_on = false;
                vec![Effect::Relight]
            }
            _ => vec![],
        }
    }

    fn timed_out(&mut self, expired: u32) -> Vec<Effect> {
        if self.phase != Phase::TurningOff || expired != self.token {
            return vec![];
        }
        if !self.retried {
            self.retried = true;
            self.token += 1;
            return vec![Effect::Signal { on: false }, Effect::AwaitConfirmation { token: self.token }];
        }
        // It may or may not be dark: light it, so the state shown is true either way.
        self.queued_off = None;
        self.announces_on = false;
        self.phase = Phase::TurningOn;
        vec![Effect::Announce(Outcome::OffFailed), Effect::Signal { on: true }, Effect::Relight]
    }

    fn relit(&mut self, ok: bool) -> Vec<Effect> {
        if self.phase != Phase::TurningOn {
            return vec![];
        }
        let announce = std::mem::take(&mut self.announces_on);
        let wants_off = self.queued_off.take() == Some(true);
        if !ok && !self.ended {
            self.phase = Phase::Off;
            return if wants_off { vec![] } else { vec![Effect::Announce(Outcome::OnFailed)] };
        }
        // After the session ended a failed relight is finished on reconnect.
        self.phase = Phase::On;
        if wants_off {
            return self.turn_off();
        }
        if ok && announce { vec![Effect::Announce(Outcome::TurnedOn)] } else { vec![] }
    }

    fn turn_off(&mut self) -> Vec<Effect> {
        self.phase = Phase::TurningOff;
        self.retried = false;
        self.token += 1;
        vec![Effect::RememberDark, Effect::Signal { on: false }, Effect::AwaitConfirmation { token: self.token }]
    }

    fn turn_on(&mut self) -> Vec<Effect> {
        self.phase = Phase::TurningOn;
        self.announces_on = true;
        // scrcpy must know too, or it darkens the panel again after its next POWER key.
        vec![Effect::Signal { on: true }, Effect::Relight]
    }
}

/// scrcpy server's `Device display turned on|off` line; `None` for every other line.
pub fn parse_log_line(line: &str) -> Option<bool> {
    match line {
        "[server] INFO: Device display turned on" => Some(true),
        "[server] INFO: Device display turned off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::Event::*;
    use super::*;
    use Effect::*;

    const ON: Event = Request { off: false };
    const OFF: Event = Request { off: true };
    const DARK: Event = Reported { on: false };
    const LIT: Event = Reported { on: true };

    /// Feeds `events` in order and returns every effect.
    fn run(p: &mut PanelPower, events: &[Event]) -> Vec<Effect> {
        events.iter().flat_map(|e| p.handle(*e)).collect()
    }

    fn dark_panel() -> PanelPower {
        let mut p = PanelPower::default();
        run(&mut p, &[DARK]);
        p
    }

    fn going_dark(token: u32) -> [Effect; 3] {
        [RememberDark, Signal { on: false }, AwaitConfirmation { token }]
    }

    // The user's bug: the mirror started with "Turn Screen Off", then the shortcut sent "off" again.
    #[test]
    fn first_toggle_after_starting_dark_turns_the_panel_on() {
        let mut p = PanelPower::default();
        assert_eq!(run(&mut p, &[DARK]), [RememberDark]);
        assert!(p.is_off());
        let toggle = Request { off: !p.is_off() };
        assert_eq!(run(&mut p, &[toggle]), [Signal { on: true }, Relight]);
        assert!(!p.is_off());
    }

    #[test]
    fn off_is_confirmed_by_the_phone_not_assumed() {
        let mut p = PanelPower::default();
        assert_eq!(run(&mut p, &[OFF]), going_dark(1));
        assert_eq!(p.phase(), Phase::TurningOff);
        assert_eq!(run(&mut p, &[DARK]), [Announce(Outcome::TurnedOff)]);
        assert_eq!(p.phase(), Phase::Off);
        // The deadline of a confirmed request does nothing.
        assert!(run(&mut p, &[ConfirmationTimedOut { token: 1 }]).is_empty());
        assert_eq!(p.phase(), Phase::Off);
    }

    // scrcpy says "on" while the glass stays black (V2437), so only the relight settles it.
    #[test]
    fn on_is_done_only_when_the_relight_is_done() {
        let mut p = dark_panel();
        run(&mut p, &[ON]);
        assert!(run(&mut p, &[LIT]).is_empty());
        assert_eq!(p.phase(), Phase::TurningOn);
        assert_eq!(run(&mut p, &[Relit(true)]), [Announce(Outcome::TurnedOn)]);
        assert_eq!(p.phase(), Phase::On);
    }

    #[test]
    fn a_failed_relight_stays_off_and_says_so() {
        let mut p = dark_panel();
        run(&mut p, &[ON]);
        assert_eq!(run(&mut p, &[Relit(false)]), [Announce(Outcome::OnFailed)]);
        assert!(p.is_off());
    }

    #[test]
    fn an_unconfirmed_off_retries_once_then_lights_the_panel() {
        let mut p = PanelPower::default();
        run(&mut p, &[OFF]);
        let late = |token| [ConfirmationTimedOut { token }];
        assert_eq!(run(&mut p, &late(1)), [Signal { on: false }, AwaitConfirmation { token: 2 }]);
        assert!(run(&mut p, &late(1)).is_empty());
        assert_eq!(run(&mut p, &late(2)), [Announce(Outcome::OffFailed), Signal { on: true }, Relight]);
        assert!(run(&mut p, &[Relit(true)]).is_empty());
        assert_eq!(p.phase(), Phase::On);
    }

    // An "off" must never land between the relight's two halves.
    #[test]
    fn a_press_during_the_relight_waits_for_it() {
        let mut p = dark_panel();
        run(&mut p, &[ON]);
        assert!(run(&mut p, &[OFF]).is_empty());
        assert!(p.is_off());
        assert_eq!(run(&mut p, &[Relit(true)]), going_dark(1));
    }

    #[test]
    fn a_double_press_ends_where_it_started() {
        let mut p = PanelPower::default();
        run(&mut p, &[OFF]);
        assert!(run(&mut p, &[ON]).is_empty());
        assert!(!p.is_off());
        assert_eq!(run(&mut p, &[DARK]), [Signal { on: true }, Relight]);
        run(&mut p, &[Relit(true)]);
        assert_eq!(p.phase(), Phase::On);

        let mut q = dark_panel();
        run(&mut q, &[ON, OFF, ON]);
        assert_eq!(run(&mut q, &[Relit(true)]), [Announce(Outcome::TurnedOn)]);
    }

    // scrcpy switches it by itself too (after a POWER key).
    #[test]
    fn what_the_server_does_by_itself_keeps_the_state_right() {
        let mut p = PanelPower::default();
        assert_eq!(run(&mut p, &[DARK]), [RememberDark]);
        assert_eq!(run(&mut p, &[LIT]), [Relight]);
        assert_eq!(p.phase(), Phase::TurningOn);
    }

    #[test]
    fn ending_the_mirror_dark_relights_the_panel() {
        for start in [DARK, OFF] {
            let mut p = PanelPower::default();
            run(&mut p, &[start]);
            assert_eq!(run(&mut p, &[SessionEnded]), [Relight]);
            assert!(!p.is_off());
            assert!(run(&mut p, &[Relit(true)]).is_empty());
            assert_eq!(p.phase(), Phase::On);
        }
        // Lit as far as Conduit knows, but the phone may be asleep: it is still looked after.
        let mut lit = PanelPower::default();
        assert_eq!(run(&mut lit, &[SessionEnded]), [Relight]);
        assert!(run(&mut lit, &[Relit(true)]).is_empty());
    }

    // The link dropped: nothing owns the panel any more, the record restores it on reconnect.
    #[test]
    fn an_unreachable_phone_at_the_end_leaves_it_to_the_record() {
        let mut p = dark_panel();
        assert_eq!(run(&mut p, &[SessionEnded, Relit(false)]), [Relight]);
        assert!(!p.is_off());
        assert_eq!(p.phase(), Phase::On);
    }

    #[test]
    fn ending_during_a_relight_does_not_start_a_second_one() {
        let mut p = dark_panel();
        run(&mut p, &[ON, OFF]);
        assert!(run(&mut p, &[SessionEnded]).is_empty());
        assert!(run(&mut p, &[Relit(true)]).is_empty());
        assert_eq!(p.phase(), Phase::On);
    }

    // A new mirror that starts dark while the last one's relight still runs ends up dark.
    #[test]
    fn a_new_dark_mirror_during_the_last_relight_is_honoured() {
        let mut p = dark_panel();
        run(&mut p, &[SessionEnded, SessionStarted]);
        assert!(run(&mut p, &[DARK]).is_empty());
        assert_eq!(run(&mut p, &[Relit(true)]), going_dark(1));
    }

    // The user woke the phone with its power button, which scrcpy does not report. A double-tap then
    // proves the glass is lit: it goes dark again instead of being taken for "already off".
    #[test]
    fn a_double_tap_on_lit_glass_darkens_it_whatever_was_believed() {
        let mut p = dark_panel();
        assert_eq!(run(&mut p, &[DoubleTapped]), going_dark(1));
        assert_eq!(run(&mut p, &[DARK]), [Announce(Outcome::TurnedOff)]);
        let mut lit = PanelPower::default();
        assert_eq!(run(&mut lit, &[DoubleTapped]), going_dark(1));
        // Already on its way: nothing more to do.
        assert!(run(&mut lit, &[DoubleTapped]).is_empty());
        assert!(lit.phase() == Phase::TurningOff && lit.is_off());
    }

    #[test]
    fn parses_only_the_servers_panel_lines() {
        assert_eq!(parse_log_line("[server] INFO: Device display turned off"), Some(false));
        assert_eq!(parse_log_line("[server] INFO: Device display turned on"), Some(true));
        for other in [
            "[server] INFO: Restoring display power",
            "INFO: Device display turned off",
            "[server] INFO: Device display turned off by x",
        ] {
            assert_eq!(parse_log_line(other), None);
        }
    }
}
