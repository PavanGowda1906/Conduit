//! What a phone that was just paired can do by now, by feature (port of `Helpers/PhoneReady.swift`): what this
//! computer has set up, what needs a yes here, and what only its owner can do, with the place to tap.

use super::phone_setup::{Grant, Granted};
use super::stays_allowed;
use crate::phone_maker::{usb_debugging, Kind};

/// In the order the card lists them: what is left to do comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    OnPhone,
    /// A click in the card is enough.
    YourYes,
    Ready,
    /// Off until somebody wants it.
    Optional,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub title: &'static str,
    pub detail: String,
    pub mark: Mark,
    /// An offer with a click of its own; [`Card::button`] leaves it alone.
    pub button: Option<&'static str>,
    /// Waits for an answer, or shows what came of one. The others stand behind "Show all".
    pub in_view: bool,
    /// The feature in a word, for the line "Works already".
    pub short: &'static str,
}

/// What is known about the phone.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts<'a> {
    /// What it said last; `None` until adb has reached it.
    pub granted: Option<&'a Granted>,
    /// adb cannot reach it now.
    pub away: bool,
    /// What it says about itself; `None` until it was asked.
    pub kind: Option<Kind>,
    /// It is being asked or set up right now.
    pub busy: bool,
    /// The user has said yes to the grants that need one.
    pub asked: bool,
    /// Its own switch for calls; `None` while the phone app has not said.
    pub calls: Option<bool>,
    /// [`stays_allowed::is_on`]; `None` leaves the offer out.
    pub stays_allowed: Option<bool>,
    /// The user asked for that, and it did not work.
    pub stays_trouble: Option<stays_allowed::Trouble>,
    /// The user asked for that here: what came of it stays in view.
    pub stays_asked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub title: String,
    pub detail: String,
    /// In this order, before anything else can happen.
    pub to_do: Vec<&'static str>,
    pub lines: Vec<Line>,
    pub busy: bool,
    /// Sets up whatever is missing, those that need a yes included.
    pub button: Option<&'static str>,
    pub close: &'static str,
}

impl Card {
    /// "Works already: alerts, files, calls".
    pub fn works(&self) -> Option<String> {
        let names: Vec<&str> = self.lines.iter().filter(|l| l.mark == Mark::Ready && !l.in_view).map(|l| l.short).collect();
        (!names.is_empty()).then(|| format!("Works already: {}", names.join(", ")))
    }
}

struct Feature {
    title: &'static str,
    short: &'static str,
    /// What it is good for, once it works.
    gives: &'static str,
    needs: &'static [Grant],
    /// The question, when some of that needs a yes.
    asks: &'static str,
}

const FEATURES: [Feature; 7] = [
    Feature {
        title: "Phone alerts",
        short: "alerts",
        gives: "Notifications and verification codes show up on this computer.",
        needs: &[Grant::NotificationAccess],
        asks: "",
    },
    Feature {
        title: "Files and photos",
        short: "files",
        gives: "Browse the phone's storage and send files both ways.",
        needs: &[Grant::AllFilesAccess, Grant::Storage],
        asks: "",
    },
    Feature {
        title: "Stays connected",
        short: "staying connected",
        gives: "The phone comes back by itself, over the cable or the same Wi-Fi.",
        needs: &[Grant::BatteryUnrestricted, Grant::Autostart, Grant::PostNotifications],
        asks: "",
    },
    Feature {
        title: "Screen and control",
        short: "the phone's screen",
        gives: "See the phone's screen here, click and type on it.",
        needs: &[Grant::ScreenCaptureNoPrompt, Grant::ConduitInput, Grant::ScreenWake],
        asks: "May this computer show the phone's screen without asking there each time, and click and type on it?",
    },
    Feature {
        title: "Phone camera",
        short: "its camera",
        gives: "Use the phone's camera on this computer: Phone camera on Home.",
        needs: &[Grant::Camera],
        asks: "May this computer use the phone's camera when you open Phone camera here?",
    },
    Feature {
        title: "Without the cable",
        short: "all of it over Wi-Fi",
        gives: "The phone's screen and its apps open over Wi-Fi too.",
        needs: &[Grant::WirelessDebuggingKeeper],
        asks: "",
    },
    Feature {
        title: "Phone nearby",
        short: "finding it nearby",
        gives: "Finds the phone over Bluetooth when the network hides it.",
        needs: &[Grant::NearbyDevices],
        asks: "",
    },
];

const LATER: &str = "Later is fine too: Settings › Set up your phone.";

impl Grant {
    /// The feature that needs it, for the list in Settings.
    pub fn feature(self) -> &'static str {
        FEATURES.iter().find(|f| f.needs.contains(&self)).map_or("", |f| f.title)
    }

    /// What the phone app calls it on its Setup page. `None`: it is not there.
    fn on_access_page(self) -> Option<&'static str> {
        match self {
            Grant::NotificationAccess => Some("Notification access"),
            Grant::AllFilesAccess | Grant::Storage => Some("All files access"),
            Grant::PostNotifications => Some("Show notifications"),
            Grant::BatteryUnrestricted => Some("Unrestricted battery"),
            Grant::NearbyDevices => Some("Nearby devices"),
            Grant::ConduitInput => Some("Control from the computer"),
            Grant::Camera => Some("Camera"),
            Grant::Autostart | Grant::ScreenWake | Grant::WirelessDebuggingKeeper | Grant::ScreenCaptureNoPrompt => None,
        }
    }

    /// Where the others are.
    fn elsewhere(self) -> Option<&'static str> {
        match self {
            Grant::Autostart => Some("On the phone, open Settings › Apps › Manage apps › Conduit and switch on Autostart."),
            Grant::ScreenWake => Some("On the phone, open Settings › Apps › Special app access › Turn screen on and allow Conduit."),
            Grant::WirelessDebuggingKeeper => Some("Only this computer can allow it: plug the phone in and press Try again."),
            Grant::ScreenCaptureNoPrompt => Some("Until then the phone asks each time you open its screen here."),
            _ => None,
        }
    }
}

/// What to do about grants the phone refused.
fn by_hand(missing: &[Grant]) -> String {
    let there: Vec<&str> = missing.iter().filter_map(|g| g.on_access_page()).collect();
    let mut say = Vec::new();
    if !there.is_empty() {
        say.push(format!("On the phone, open Conduit › Setup and allow {}.", there.join(" and ")));
    }
    say.extend(missing.iter().filter_map(|g| g.elsewhere()).map(str::to_owned));
    say.join(" ")
}

fn line(f: &Feature, granted: &Granted, asked: bool) -> Option<Line> {
    // One this phone's Android does not have is no part of it.
    let known: Vec<Grant> = f.needs.iter().copied().filter(|g| granted.contains_key(g)).collect();
    if known.is_empty() {
        return None;
    }
    let missing: Vec<Grant> = known.into_iter().filter(|g| granted.get(g) != Some(&true)).collect();
    let (yes, refused): (Vec<Grant>, Vec<Grant>) = missing.into_iter().partition(|g| g.needs_explicit_consent() && !asked);
    let (detail, mark) = if !refused.is_empty() {
        (by_hand(&refused), Mark::OnPhone)
    } else if !yes.is_empty() {
        (f.asks.to_owned(), Mark::YourYes)
    } else {
        (f.gives.to_owned(), Mark::Ready)
    };
    Some(Line { title: f.title, detail, mark, button: None, in_view: mark <= Mark::YourYes, short: f.short })
}

fn calls(on: bool) -> Line {
    let (detail, mark) = if on {
        ("See that the phone rings, and answer or decline from here.", Mark::Ready)
    } else {
        ("If you want them here: on the phone, open Conduit › Settings and switch on Calls.", Mark::Optional)
    };
    Line { title: "Calls", detail: detail.to_owned(), mark, button: None, in_view: false, short: "calls" }
}

fn stays(on: bool, facts: &Facts) -> Line {
    let (detail, mark, button) = if on {
        (format!("{}{}", stays_allowed::WHEN_ON, stays_allowed::UNDO), Mark::Ready, None)
    } else if let Some(trouble) = facts.stays_trouble {
        (stays_allowed::words(trouble, facts.kind), Mark::Optional, Some("Try again"))
    } else {
        (stays_allowed::WHEN_OFF.to_owned(), Mark::Optional, Some(stays_allowed::BUTTON))
    };
    let button = button.filter(|_| !facts.away);
    Line { title: stays_allowed::TITLE, detail, mark, button, in_view: button.is_some() || facts.stays_asked, short: "staying allowed" }
}

pub fn card(phone: &str, facts: Facts) -> Card {
    let phone = if phone.trim().is_empty() { "Your phone" } else { phone };
    let Some(granted) = facts.granted.filter(|g| !g.is_empty()) else {
        let (title, detail, to_do) = if facts.busy {
            let detail = "This computer allows what Conduit needs on the phone. Leave the cable in for a moment.";
            (format!("Setting up {phone}…"), detail.to_owned(), Vec::new())
        } else {
            let detail = "Plug it in once with a USB cable and this computer sets up the rest for you. The phone needs USB \
                          debugging for that:";
            (format!("{phone} is paired"), detail.to_owned(), usb_debugging(None).to_vec())
        };
        let without = Line {
            title: "No cable?",
            detail: "On the phone, open Conduit › Setup and allow what is listed there.".to_owned(),
            mark: Mark::Optional,
            button: None,
            in_view: true,
            short: "",
        };
        let lines = if facts.busy { Vec::new() } else { vec![without] };
        return Card { title, detail, to_do, lines, busy: facts.busy, button: None, close: "Not now" };
    };
    let mut lines: Vec<Line> = FEATURES.iter().filter_map(|f| line(f, granted, facts.asked)).collect();
    lines.extend(facts.calls.map(calls));
    if let Some((maker, path)) = facts.kind.and_then(|k| k.maker).and_then(|m| Some((m, m.keeps_open()?))) {
        lines.push(Line {
            title: "If the phone closes Conduit",
            detail: format!("Phones by {} may do that to save power. There: {path}", maker.name()),
            mark: Mark::Optional,
            button: None,
            in_view: false,
            short: "",
        });
    }
    lines.sort_by_key(|l| l.mark);
    // Above all that is fine, or nobody would see it; and it stays there, to show what came of the click.
    let left = lines.iter().take_while(|l| l.mark <= Mark::YourYes).count();
    if let Some(on) = facts.stays_allowed {
        lines.insert(left, stays(on, &facts));
    }
    let count = |m| lines.iter().filter(|l| l.mark == m).count();
    let (refused, yes) = (count(Mark::OnPhone), count(Mark::YourYes));
    let title = match refused + yes {
        0 => "Everything is set up".to_owned(),
        1 => format!("{phone} is paired. One thing is left"),
        n => format!("{phone} is paired. {n} things are left"),
    };
    let detail = if facts.away && yes + refused > 0 {
        format!("Plug the phone in again to go on. {LATER}")
    } else if refused > 0 {
        let switch = facts.kind.and_then(Kind::switch_in_the_way);
        let hint = switch.map(|s| format!(" A switch on the phone may be in the way: {s}")).unwrap_or_default();
        format!("The phone did not let this computer do everything: see below. {LATER}{hint}")
    } else if yes == 1 {
        format!("One more yes from you, then everything here works. {LATER}")
    } else if yes > 1 {
        format!("Two questions for you, then everything here works. {LATER}")
    } else {
        "You can unplug it: Conduit goes on over Wi-Fi while both are on the same network.".to_owned()
    };
    let button = match (yes, refused) {
        (0, 0) => None,
        _ if facts.away => None,
        (0, _) => Some("Try again"),
        (1, _) => Some("Allow"),
        _ => Some("Allow both"),
    };
    let close = if yes + refused == 0 { "Done" } else { "Not now" };
    Card { title, detail, to_do: Vec::new(), lines, busy: facts.busy, button, close }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::phone_setup::System;

    fn all(sdk: u32, xiaomi: bool, on: bool) -> Granted {
        System { sdk, xiaomi }.needs().into_iter().map(|g| (g, on)).collect()
    }

    fn mark(c: &Card, title: &str) -> Option<Mark> {
        c.lines.iter().find(|l| l.title == title).map(|l| l.mark)
    }

    #[test]
    fn every_grant_belongs_to_one_feature_and_has_a_way_out() {
        for g in Grant::ALL {
            assert_eq!(FEATURES.iter().filter(|f| f.needs.contains(&g)).count(), 1, "{g:?}");
            let asks = FEATURES.iter().any(|f| f.needs.contains(&g) && !f.asks.is_empty());
            assert!(asks || !g.needs_explicit_consent(), "{g:?} has no question");
            assert!(!g.feature().is_empty());
            assert!(g.on_access_page().is_some() != g.elsewhere().is_some(), "{g:?}");
        }
    }

    #[test]
    fn a_phone_with_everything_is_ready_and_nothing_is_asked() {
        let g = all(36, false, true);
        let c = card("V2437", Facts { granted: Some(&g), ..Facts::default() });
        assert_eq!((c.title.as_str(), c.button, c.close), ("Everything is set up", None, "Done"));
        assert_eq!(c.lines.len(), 7);
        assert!(c.lines.iter().all(|l| l.mark == Mark::Ready) && c.to_do.is_empty() && c.detail.contains("unplug"));
    }

    #[test]
    fn right_after_pairing_only_a_yes_is_left() {
        let mut g = all(36, false, true);
        g.insert(Grant::ScreenCaptureNoPrompt, false);
        g.insert(Grant::ConduitInput, false);
        let c = card("", Facts { granted: Some(&g), ..Facts::default() });
        assert_eq!((c.title.as_str(), c.button), ("Your phone is paired. One thing is left", Some("Allow")));
        assert_eq!((c.lines[0].title, c.lines[0].mark), ("Screen and control", Mark::YourYes));
        assert_eq!(c.lines.iter().filter(|l| l.mark == Mark::Ready).count(), 6);
        // The camera is a question of its own.
        let mut both = g.clone();
        both.insert(Grant::Camera, false);
        let c = card("", Facts { granted: Some(&both), ..Facts::default() });
        assert_eq!((c.lines[1].title, c.lines[1].mark, c.button), ("Phone camera", Mark::YourYes, Some("Allow both")));
        assert!(c.lines[1].detail.contains("the phone's camera") && c.detail.starts_with("Two questions"));
        assert!(c.title.ends_with("2 things are left"), "{}", c.title);
        // Said yes, and the phone refused all the same: the same question again would lead nowhere.
        let c = card("", Facts { granted: Some(&g), asked: true, ..Facts::default() });
        assert_eq!((mark(&c, "Screen and control"), c.button), (Some(Mark::OnPhone), Some("Try again")));
        let l = c.lines.iter().find(|l| l.mark == Mark::OnPhone).unwrap();
        assert!(l.detail.contains("Conduit › Setup and allow Control from the computer."), "{}", l.detail);
    }

    #[test]
    fn what_the_phone_refused_says_where_to_tap() {
        let mut g = all(35, false, true);
        g.insert(Grant::NotificationAccess, false);
        let c = card("X", Facts { granted: Some(&g), ..Facts::default() });
        assert_eq!((c.title.as_str(), c.button), ("X is paired. One thing is left", Some("Try again")));
        assert_eq!(c.lines[0].detail, "On the phone, open Conduit › Setup and allow Notification access.");
        assert!(!c.detail.contains("Security settings") && !c.detail.contains("unplug"));
        let mut g = all(31, true, true);
        g.insert(Grant::Autostart, false);
        g.insert(Grant::BatteryUnrestricted, false);
        g.insert(Grant::AllFilesAccess, false);
        let c = card("X", Facts { granted: Some(&g), ..Facts::default() });
        assert_eq!(c.title, "X is paired. 2 things are left");
        assert!(!c.detail.contains("Security settings"));
        let with = |said| card("X", Facts { granted: Some(&g), kind: Kind::parse(said), ..Facts::default() });
        assert!(with("Xiaomi\nV140\n\n1\n0\n").detail.contains("Security settings"));
        assert!(!with("Xiaomi\nV140\n\n1\n1\n").detail.contains("A switch"), "it is on: something else is in the way");
        assert!(with("OPPO\n\n\n\n\n").detail.contains("Disable permission monitoring"));
        // Told once, with nothing refused too, and it is no homework.
        let vivo = Facts { granted: Some(&all(36, false, true)), kind: Kind::parse("vivo\n\n\n\n\n"), ..Facts::default() };
        let c2 = card("X", vivo);
        assert_eq!((c2.title.as_str(), c2.close), ("Everything is set up", "Done"));
        assert!(c2.lines.last().unwrap().detail.contains("Background power consumption management"));
        assert_eq!(c2.lines.last().unwrap().mark, Mark::Optional);
        let l = &c.lines[1];
        assert!(l.detail.contains("allow Unrestricted battery.") && l.detail.contains("switch on Autostart"), "{}", l.detail);
    }

    #[test]
    fn what_this_android_does_not_have_is_not_mentioned() {
        let g = all(29, false, true);
        let c = card("Old", Facts { granted: Some(&g), ..Facts::default() });
        assert_eq!((mark(&c, "Without the cable"), mark(&c, "Phone nearby")), (None, None));
        assert_eq!(mark(&c, "Files and photos"), Some(Mark::Ready));
        assert_eq!(c.title, "Everything is set up");
    }

    #[test]
    fn calls_are_offered_and_never_nagged_about() {
        let g = all(36, false, true);
        let with = |calls| card("X", Facts { granted: Some(&g), calls, ..Facts::default() });
        assert_eq!(mark(&with(None), "Calls"), None);
        assert_eq!(mark(&with(Some(true)), "Calls"), Some(Mark::Ready));
        let off = with(Some(false));
        assert_eq!(mark(&off, "Calls"), Some(Mark::Optional));
        assert_eq!((off.title.as_str(), off.button), ("Everything is set up", None));
    }

    /// It lowers the phone's protection, so it is never part of the big button and never left to do.
    #[test]
    fn staying_allowed_is_an_offer_of_its_own() {
        let g = all(36, false, true);
        let with = |on: Option<bool>, refused: bool, away, said: &str| {
            let facts = Facts { granted: Some(&g), away, kind: Kind::parse(said), stays_allowed: on, stays_trouble: refused.then_some(stays_allowed::Trouble::Refused), ..Facts::default() };
            card("X", facts)
        };
        assert_eq!(mark(&with(None, false, false, ""), stays_allowed::TITLE), None);
        let off = with(Some(false), false, false, "");
        let l = &off.lines[0];
        assert_eq!((l.title, l.mark, l.button), (stays_allowed::TITLE, Mark::Optional, Some("Keep allowed")));
        assert!(l.detail.contains("every computer this phone has allowed"));
        assert_eq!((off.title.as_str(), off.button, off.close), ("Everything is set up", None, "Done"));
        assert!(l.in_view, "an offer waits for its answer");
        let mut camera = g.clone();
        camera.insert(Grant::Camera, false);
        let c = card("X", Facts { granted: Some(&camera), stays_allowed: Some(false), ..Facts::default() });
        assert_eq!((c.button, c.lines[1].title), (Some("Allow"), stays_allowed::TITLE), "the yes to the camera is about the camera only");
        assert_eq!(with(Some(false), false, true, "").lines[0].button, None);
        let on = with(Some(true), false, false, "");
        let l = &on.lines[0];
        assert_eq!((l.title, l.mark, l.button), (stays_allowed::TITLE, Mark::Ready, None), "it stays where the click was");
        assert!(l.detail.contains("Settings › Set up your phone"));
        let refused = with(Some(false), true, false, "Xiaomi\nV140\n\n1\n\n");
        let l = &refused.lines[0];
        assert_eq!((l.button, refused.close), (Some("Try again"), "Done"));
        assert!(l.detail.contains("Disable adb authorization timeout") && l.detail.contains("Security settings"));
    }

    #[test]
    fn only_what_needs_an_answer_is_in_view() {
        let mut g = all(36, false, true);
        g.insert(Grant::NotificationAccess, false);
        g.insert(Grant::Camera, false);
        let facts = Facts { granted: Some(&g), calls: Some(true), stays_allowed: Some(false), ..Facts::default() };
        let c = card("X", facts);
        let shown: Vec<&str> = c.lines.iter().filter(|l| l.in_view).map(|l| l.title).collect();
        assert_eq!(shown, ["Phone alerts", "Phone camera", stays_allowed::TITLE]);
        assert_eq!(c.title, "X is paired. 2 things are left", "an offer is not left to do");
        assert_eq!(
            c.works().as_deref(),
            Some("Works already: files, staying connected, the phone's screen, all of it over Wi-Fi, finding it nearby, calls")
        );
        // The answer to the offer stays where the click was, and only then.
        let stays = |stays_asked| {
            let c = card("X", Facts { stays_allowed: Some(true), stays_asked, ..facts });
            c.lines.iter().any(|l| l.title == stays_allowed::TITLE && l.in_view)
        };
        assert!(stays(true) && !stays(false));
    }

    /// Paired by QR code: nothing but a cable gets any further.
    #[test]
    fn a_phone_out_of_reach_is_told_to_be_plugged_in() {
        let none = Granted::new();
        for granted in [None, Some(&none)] {
            let c = card("X", Facts { granted, ..Facts::default() });
            assert_eq!((c.title.as_str(), c.button, c.close), ("X is paired", None, "Not now"));
            assert!(c.lines.len() == 1 && c.lines[0].detail.contains("Conduit › Setup"));
            assert!(c.detail.contains("USB cable") && c.to_do.len() == 3 && !c.busy);
        }
        let mut g = all(36, false, true);
        g.insert(Grant::ConduitInput, false);
        let c = card("X", Facts { granted: Some(&g), away: true, ..Facts::default() });
        assert!(c.detail.starts_with("Plug the phone in again") && c.lines.len() == 7);
        assert_eq!((c.button, c.close), (None, "Not now"));
        let c = card("X", Facts { busy: true, ..Facts::default() });
        assert!(c.title.starts_with("Setting up") && c.busy && c.to_do.is_empty() && c.lines.is_empty());
    }
}
