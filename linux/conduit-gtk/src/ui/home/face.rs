//! What Home shows and says, by where the phone is: the guide, the one card that leads back to a phone that is away, or
//! the phone. The status pill and the phone's panel take their words from here too, so that all three say the same. No GTK.

use super::{phase, Phase};
use crate::state::{ago, NextStep, StateData};
use conduit_ffi::{ActiveRoute, ConnectionProblem, TransportMode};
use conduit_platform::lan::InterfaceKind;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// No phone was ever paired.
    Guide,
    Away,
    Connected,
}

/// A link that broke off is mostly back within this. Until then Home stays as it is.
pub const SHORT_LOSS: Duration = Duration::from_secs(4);

/// `lost`: how long ago a running connection broke off.
pub fn face(d: &StateData, lost: Option<Duration>) -> Face {
    match phase(d) {
        Phase::NotPaired => Face::Guide,
        Phase::Live => Face::Connected,
        Phase::Connecting if lost.is_some_and(|t| t < SHORT_LOSS) => Face::Connected,
        _ => Face::Away,
    }
}

/// Nobody paired a phone here yet. `knows_phones`: the settings list one, while the key store has not answered.
pub fn is_new(d: &StateData, knows_phones: bool) -> bool {
    d.paired.as_ref().map_or(!knows_phones, Option::is_none)
}

/// The state of the phone in use, in a word: the same one everywhere.
pub fn word(d: &StateData) -> &'static str {
    match phase(d) {
        Phase::Loading => "Starting…",
        Phase::NotPaired => "Not paired",
        Phase::Live => route_word(d),
        Phase::Connecting if d.next_step() == NextStep::PairAgain || waits_for_the_phone(d) => "Not connected",
        Phase::Connecting if about_to_connect(d) => "Connecting…",
        Phase::Connecting => "Looking…",
        Phase::Offline => "Not connected",
    }
}

fn route_word(d: &StateData) -> &'static str {
    match (&d.session.route, d.medium) {
        (ActiveRoute::Usb, _) | (_, InterfaceKind::UsbTether) => "Cable",
        (_, InterfaceKind::Wifi) => "Wi-Fi",
        (_, InterfaceKind::Other) => "Network",
        _ => d.route_label(),
    }
}

/// "Connected by cable".
pub fn connected_words(d: &StateData) -> String {
    match route_word(d) {
        "Cable" => "Connected by cable".to_owned(),
        "Network" => "Connected over your network".to_owned(),
        way => format!("Connected over {way}"),
    }
}

/// It is there, or was a moment ago, and nothing speaks against it.
fn about_to_connect(d: &StateData) -> bool {
    let there = d.active_phone().is_some_and(|p| p.nearby || p.on_cable);
    d.session.problem.is_none() && (there || d.had_session || d.just_paired())
}

/// Paused or switched off there: only the phone can end that.
fn waits_for_the_phone(d: &StateData) -> bool {
    matches!(d.session.problem, Some(ConnectionProblem::PausedOnPhone | ConnectionProblem::TurnedOffOnPhone))
}

/// "Not connected · last seen 1 h ago".
pub fn not_connected(d: &StateData, now_ms: i64) -> String {
    match d.active_phone().and_then(|p| p.last_seen_ms) {
        Some(t) => format!("Not connected · last seen {}", ago(now_ms.saturating_sub(t))),
        None => "Not connected".to_owned(),
    }
}

/// The line under the phone's name. `lost` as in [`face`].
pub fn status_line(d: &StateData, now_ms: i64, lost: Option<Duration>) -> String {
    match (phase(d), face(d, lost)) {
        (Phase::Loading, _) => "Starting…".to_owned(),
        (Phase::NotPaired, _) => "Your phone and this computer, together. No account, no server".to_owned(),
        (Phase::Live, _) => {
            let mut line = connected_words(d);
            if let Some(b) = d.telemetry.as_ref().filter(|_| !d.telemetry_stale).map(|t| &t.battery) {
                line.push_str(&format!(" · {}%{}", b.level_pct.min(100), if b.is_charging { ", charging" } else { "" }));
            }
            line
        }
        (_, Face::Connected) => "Connecting…".to_owned(),
        _ => not_connected(d, now_ms),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Connect,
    TryNow,
    PairAgain,
}

/// The one card while the phone is away: what is going on, what to do, and the button for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Away {
    pub title: String,
    pub text: String,
    pub button: Option<(&'static str, Step)>,
}

/// `None`: nothing is known yet.
pub fn away(d: &StateData) -> Option<Away> {
    let name = d.phone_name();
    let card = |title: String, text: String, button| Some(Away { title, text, button });
    match phase(d) {
        Phase::Loading if d.keyring_asks => {
            let text = "Enter its password in the window that asks for it, maybe behind this one.";
            return card("Your keyring is locked".to_owned(), text.to_owned(), None);
        }
        Phase::Loading | Phase::NotPaired | Phase::Live => return None,
        Phase::Offline | Phase::Connecting => {}
    }
    if let Some(why) = d.problem_text().filter(|_| d.needs_keyring().is_some()) {
        return card(format!("The key for {name} is out of reach"), why, Some((d.connect_label(), Step::Connect)));
    }
    match (d.next_step(), &d.session.problem) {
        (NextStep::PairAgain, _) => card(
            format!("Pair {name} again"),
            "The phone no longer accepts this computer. That happens after Conduit was reset or installed anew there.".to_owned(),
            Some(("Pair again", Step::PairAgain)),
        ),
        (NextStep::Connect, problem) => {
            let why = d.cable_note().or_else(|| d.last_error.clone()).or_else(|| problem.as_ref().and_then(|_| d.problem_text()));
            let text = why.unwrap_or_else(|| "Connect looks for the phone again, on the cable and on this Wi-Fi.".to_owned());
            card(format!("Not looking for {name}"), text, Some(("Connect", Step::Connect)))
        }
        (_, Some(ConnectionProblem::PausedOnPhone)) => card(format!("Paused on {name}"), d.problem_text().unwrap_or_default(), None),
        (_, Some(ConnectionProblem::TurnedOffOnPhone)) => {
            card(format!("Conduit is off on {name}"), d.problem_text().unwrap_or_default(), None)
        }
        _ if about_to_connect(d) => {
            card(format!("Connecting to {name}…"), "This takes a few seconds.".to_owned(), Some(("Try now", Step::TryNow)))
        }
        (_, problem) => {
            // It is just not here: the sentence for that says more than the reason does.
            let gone = matches!(
                problem,
                None | Some(ConnectionProblem::NoLanAddress | ConnectionProblem::PhoneUnreachable | ConnectionProblem::UsbUnavailable)
            );
            let closed = matches!(problem, Some(ConnectionProblem::ConnectionRefused))
                .then(|| "Conduit isn't running on the phone. Open it there, and it connects by itself.".to_owned());
            let why = d.cable_note().or(closed).or_else(|| d.problem_text().filter(|_| !gone));
            let text = why.unwrap_or_else(|| way_back(d.transport_mode).to_owned());
            card(format!("Looking for {name}…"), text, Some(("Try now", Step::TryNow)))
        }
    }
}

/// How the phone comes back, for the chosen connection mode.
fn way_back(mode: TransportMode) -> &'static str {
    match mode {
        TransportMode::Auto => {
            "Plug in the cable, or bring the phone onto the same Wi-Fi with Conduit open. It connects by itself."
        }
        TransportMode::UsbOnly => "Plug in the cable: Conduit is set to use only that. It connects by itself.",
        TransportMode::WifiOnly => {
            "Bring the phone onto the same Wi-Fi with Conduit open: Conduit is set to use only that. It connects by itself."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{PairedSummary, PhoneInfo};
    use conduit_ffi::ConnState;

    fn paired() -> StateData {
        StateData {
            paired: Some(Some(PairedSummary { peer_id: "p".into(), name: "V2437".into(), last_lan_host: None })),
            phones: vec![PhoneInfo { peer_id: "p".into(), name: "V2437".into(), last_seen_ms: Some(0), ..Default::default() }],
            ..Default::default()
        }
    }

    fn trying(state: ConnState, problem: Option<ConnectionProblem>) -> StateData {
        let mut d = paired();
        d.client_alive = true;
        d.session.state = state;
        d.session.problem = problem;
        d
    }

    fn live(route: ActiveRoute) -> StateData {
        let mut d = trying(ConnState::Active, None);
        d.session.route = route;
        d.had_session = true;
        d
    }

    fn wifi() -> ActiveRoute {
        ActiveRoute::Wifi { host: "h".into(), port: 1 }
    }

    const HOUR: i64 = 3_600_000;

    #[test]
    fn home_is_one_of_three() {
        assert_eq!(face(&StateData { paired: Some(None), ..Default::default() }, None), Face::Guide);
        assert_eq!(face(&StateData::default(), None), Face::Away, "nobody knows yet");
        assert_eq!(face(&paired(), None), Face::Away);
        assert_eq!(face(&live(ActiveRoute::Usb), None), Face::Connected);
        assert_eq!(face(&trying(ConnState::Connecting, None), None), Face::Away);
    }

    #[test]
    fn a_short_loss_changes_no_page_and_a_disconnect_does_at_once() {
        let d = trying(ConnState::Reconnecting, None);
        assert_eq!(face(&d, Some(Duration::from_secs(1))), Face::Connected);
        assert_eq!(status_line(&d, HOUR, Some(Duration::from_secs(1))), "Connecting…");
        assert_eq!(face(&d, Some(SHORT_LOSS)), Face::Away);
        assert_eq!(status_line(&d, HOUR, Some(SHORT_LOSS)), "Not connected · last seen 1 h ago");
        let d = trying(ConnState::Disconnected, None);
        assert_eq!(face(&d, Some(Duration::from_millis(10))), Face::Away);
    }

    #[test]
    fn the_way_in_is_the_guide_until_a_phone_is_paired() {
        let d = |paired| StateData { paired, ..Default::default() };
        assert!(is_new(&d(Some(None)), true));
        assert!(!is_new(&paired(), false));
        // Before the key store has answered the settings know better than nothing.
        assert!(is_new(&d(None), false) && !is_new(&d(None), true));
    }

    #[test]
    fn the_line_says_how_it_is_connected_and_the_battery() {
        let mut d = live(ActiveRoute::Usb);
        assert_eq!(status_line(&d, 0, None), "Connected by cable");
        let mut t = crate::state::empty_telemetry();
        t.battery.level_pct = 82;
        t.battery.is_charging = true;
        t.battery.temp_tenths_c = 310;
        d.telemetry = Some(t.clone());
        d.latency_ms = Some(3);
        assert_eq!(status_line(&d, 0, None), "Connected by cable · 82%, charging");
        t.battery.is_charging = false;
        d.telemetry = Some(t);
        d.session.route = wifi();
        assert_eq!(status_line(&d, 0, None), "Connected over Wi-Fi · 82%");
        // A reading from before the link dropped is not shown as current.
        d.telemetry_stale = true;
        assert_eq!(status_line(&d, 0, None), "Connected over Wi-Fi");
        d.medium = InterfaceKind::Ethernet;
        assert_eq!(status_line(&d, 0, None), "Connected over Ethernet");
        d.medium = InterfaceKind::UsbTether;
        assert_eq!(status_line(&d, 0, None), "Connected by cable");
        let mut d = paired();
        assert_eq!(status_line(&d, HOUR, None), "Not connected · last seen 1 h ago");
        d.phones[0].last_seen_ms = None;
        assert_eq!(status_line(&d, HOUR, None), "Not connected");
    }

    #[test]
    fn one_state_has_one_word() {
        assert_eq!(word(&live(ActiveRoute::Usb)), "Cable");
        assert_eq!(word(&live(wifi())), "Wi-Fi");
        assert_eq!(word(&paired()), "Not connected");
        // None of the steps to a connection is a state of its own.
        for s in [ConnState::EnsuringForward, ConnState::StartingService, ConnState::Connecting, ConnState::Handshaking] {
            let mut d = trying(s, None);
            assert_eq!(word(&d), "Looking…");
            assert_eq!(away(&d).unwrap().title, "Looking for V2437…");
            d.phones[0].nearby = true;
            assert_eq!(word(&d), "Connecting…");
            assert_eq!(away(&d).unwrap().title, "Connecting to V2437…");
        }
        let d = trying(ConnState::Reconnecting, Some(ConnectionProblem::PhoneUnreachable));
        assert_eq!((word(&d), away(&d).unwrap().title.as_str()), ("Looking…", "Looking for V2437…"));
        for p in [ConnectionProblem::PausedOnPhone, ConnectionProblem::AuthRejected] {
            assert_eq!(word(&trying(ConnState::Reconnecting, Some(p))), "Not connected");
        }
    }

    #[test]
    fn the_card_offers_the_one_step_that_helps() {
        let button = |d: &StateData| away(d).and_then(|a| a.button);
        let retry = Some(("Try now", Step::TryNow));
        assert_eq!(button(&paired()), Some(("Connect", Step::Connect)));
        assert_eq!(button(&trying(ConnState::Connecting, None)), retry);
        assert_eq!(button(&trying(ConnState::Reconnecting, Some(ConnectionProblem::ConnectionRefused))), retry);
        // A new code helps only a phone that refuses the key.
        assert_eq!(button(&trying(ConnState::Reconnecting, Some(ConnectionProblem::AuthRejected))), Some(("Pair again", Step::PairAgain)));
        for p in [ConnectionProblem::PausedOnPhone, ConnectionProblem::TurnedOffOnPhone] {
            assert_eq!(button(&trying(ConnState::Reconnecting, Some(p))), None, "only the phone ends that");
        }
        assert_eq!(away(&live(ActiveRoute::Usb)), None);
        assert_eq!(away(&StateData::default()), None);
        let locked = StateData { keyring_asks: true, ..Default::default() };
        assert!(away(&locked).unwrap().text.contains("Enter its password"));
    }

    #[test]
    fn the_card_says_how_the_phone_comes_back() {
        let mut d = trying(ConnState::Reconnecting, Some(ConnectionProblem::PhoneUnreachable));
        assert!(away(&d).unwrap().text.starts_with("Plug in the cable, or bring the phone onto the same Wi-Fi"));
        d.transport_mode = TransportMode::UsbOnly;
        assert!(away(&d).unwrap().text.starts_with("Plug in the cable: Conduit is set"));
        // What is in the way is said instead.
        d.usb_cable = conduit_ffi::UsbCable::Several(2);
        assert!(away(&d).unwrap().text.starts_with("Two phones are plugged in"));
        let d = trying(ConnState::Reconnecting, Some(ConnectionProblem::ConnectionRefused));
        assert!(away(&d).unwrap().text.starts_with("Conduit isn't running on the phone"));
        let mut d = paired();
        d.last_error = Some("The connection could not be started".into());
        assert_eq!(away(&d).unwrap().text, "The connection could not be started");
    }
}
