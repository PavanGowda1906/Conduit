//! A phone call that is started on this computer: the number somebody typed, and how the call stands until it is over.
//! The Mac app's `PhoneNumber.swift`. Memory only; a number is never logged.

use std::time::Duration;

/// A phone number somebody typed.
#[derive(Clone, PartialEq, Eq)]
pub struct PhoneNumber {
    dial: String,
    shown: String,
}

/// So that no log line can carry it.
impl std::fmt::Debug for PhoneNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneNumber(…)")
    }
}

impl PhoneNumber {
    /// `None`: this is no number to call. Codes with `*` and `#` are none: they can change something on the phone or cost money.
    pub fn parse(text: &str) -> Option<PhoneNumber> {
        let text = text.trim();
        let shown = match text.get(..4) {
            Some(start) if start.eq_ignore_ascii_case("tel:") => &text[4..],
            _ => text,
        };
        if shown.chars().count() > 40 || is_something_else(shown) {
            return None;
        }
        let (plus, rest) = shown.strip_prefix('+').map_or(("", shown), |r| ("+", r));
        // `+49 (0)30 …`: the zero is only for calls inside the country.
        let bare = if plus.is_empty() { rest.to_owned() } else { rest.replace("(0)", "") };
        let is_between = |c: char| " \u{a0}\u{202f}-\u{2010}\u{2011}\u{2013}./()".contains(c);
        if !bare.chars().all(|c| c.is_ascii_digit() || is_between(c)) {
            return None;
        }
        let digits: String = bare.chars().filter(char::is_ascii_digit).collect();
        (3..=15).contains(&digits.len()).then(|| PhoneNumber { dial: format!("{plus}{digits}"), shown: shown.to_owned() })
    }

    /// Digits, perhaps after a plus: safe in a command to the phone.
    pub fn dial(&self) -> &str {
        &self.dial
    }

    /// As it was typed.
    pub fn shown(&self) -> &str {
        &self.shown
    }
}

/// Dates and network addresses are made of the same signs.
fn is_something_else(text: &str) -> bool {
    let parts: Vec<usize> = text.split(['.', '/', '-']).map(|p| p.chars().count()).collect();
    match parts[..] {
        [a, b, c, d] => text.matches('.').count() == 3 && [a, b, c, d].iter().all(|n| (1..=3).contains(n)),
        [a, 1 | 2, c] => matches!(a, 1 | 2) && matches!(c, 2 | 4) || a == 4 && matches!(c, 1 | 2),
        _ => false,
    }
}

/// No log line can carry it either.
#[derive(Clone, PartialEq, Eq)]
struct Name(String);

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Name(…)")
    }
}

/// What the phone says about its call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallNow {
    Idle,
    Ringing,
    Talking,
}

/// The call that was started on this computer: until it is up, and as long as it lasts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnCall {
    number: Option<PhoneNumber>,
    /// From the phone's contacts, when it was picked there.
    name: Option<Name>,
    is_up: bool,
    is_late: bool,
}

impl OwnCall {
    /// How long the phone may take before something must be in the way there.
    pub const PATIENCE: Duration = Duration::from_secs(8);
    /// Somebody may still answer the phone's question about the SIM card.
    pub const LONG_PATIENCE: Duration = Duration::from_secs(60);

    pub const TITLE: &'static str = "Call a number";
    pub const DETAIL: &'static str = "Your phone makes the call, with its own SIM card.";
    pub const NO_WAY: &'static str = "For that the phone needs the cable, or Screen over Wi-Fi turned on";
    pub const IN_CALL: &'static str = "The phone is in a call already";
    pub const NO_PHONE: &'static str = "This device can't make phone calls";
    pub const SLOW: &'static str = "The phone hasn't started the call. Have a look at it: it may be asking which SIM card to use. \
                                    Emergency numbers have to be dialled on the phone.";
    pub const REFUSED: &'static str = "The phone did not let this computer start a call. Dial the number on the phone.";
    /// Calls are not shown here, so nothing more will be said about it.
    pub const ON_PHONE: &'static str = "The call is on the phone now";

    pub fn start(&mut self, number: PhoneNumber, name: Option<String>) {
        *self = OwnCall { number: Some(number), name: name.map(Name), ..OwnCall::default() };
    }

    /// Whom it goes to.
    pub fn who(&self) -> Option<&str> {
        self.name.as_ref().map(|n| n.0.as_str()).or_else(|| self.number.as_ref().map(PhoneNumber::shown))
    }

    /// What the phone says. `None`: nothing right now, as while the connection blinks.
    pub fn phone(&mut self, now: Option<CallNow>, is_incoming: bool) {
        match now {
            _ if self.number.is_none() => {}
            None => {}
            Some(CallNow::Idle) => {
                if self.is_up {
                    *self = OwnCall::default();
                }
            }
            // Somebody else may call before the phone gets to it.
            Some(_) => self.is_up |= !is_incoming,
        }
    }

    /// It takes long. It may still come, and another try is allowed.
    pub fn late(&mut self) {
        self.is_late |= self.is_starting();
    }

    /// It did not come.
    pub fn give_up(&mut self) {
        if !self.is_up {
            *self = OwnCall::default();
        }
    }

    pub fn is_starting(&self) -> bool {
        self.number.is_some() && !self.is_up && !self.is_late
    }

    /// The phone has it.
    pub fn is_up(&self) -> bool {
        self.is_up
    }

    /// Whom it goes to, once it is up.
    pub fn caller(&self) -> Option<&str> {
        self.who().filter(|_| self.is_up)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dial(typed: &str) -> Option<String> {
        PhoneNumber::parse(typed).map(|n| n.dial().to_owned())
    }

    #[test]
    fn a_number_is_read_as_people_write_it() {
        for (typed, wanted) in [
            ("+49 (0)30 123-456", "+4930123456"),
            ("(212) 555-0100", "2125550100"),
            ("01.23.45.67.89", "0123456789"),
            ("tel:+15550100", "+15550100"),
            ("  98450 12345\n", "9845012345"),
            ("121", "121"),
            ("030/123456", "030123456"),
            ("212.555.0100", "2125550100"),
            ("(0)30 123456", "030123456"),
        ] {
            assert_eq!(dial(typed).as_deref(), Some(wanted), "{typed}");
        }
        assert_eq!(PhoneNumber::parse("+1 (212) 555-0100").map(|n| n.shown().to_owned()).as_deref(), Some("+1 (212) 555-0100"));
    }

    #[test]
    fn anything_else_is_none() {
        for typed in [
            "", "12", "*#06#", "*21*0301234#", "#31#030123456", "030 12345x", "ring 0301234", "31.12.2026", "2026-12-31", "1/2/26",
            "192.168.1.20", "1234567890123456", "+", "030+123", "٠٣٠١٢٣٤", "030;12345", "030,,1", "030 $(id)", "1.5", "é", "tel",
        ] {
            assert_eq!(dial(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_number_never_shows_in_a_log() {
        let mut call = OwnCall::default();
        call.start(PhoneNumber::parse("0301234567").expect("a number"), Some("Ana".into()));
        assert!(!format!("{call:?}").contains("030") && !format!("{call:?}").contains("Ana"));
        assert_eq!(call.who(), Some("Ana"));
    }

    #[test]
    fn a_call_started_here_lasts_until_the_phone_says_it_is_over() {
        let number = PhoneNumber::parse("0301234567").expect("a number");
        let none = OwnCall::default();
        let mut call = OwnCall::default();
        call.phone(Some(CallNow::Talking), false);
        assert_eq!(call, none, "started on the phone");
        call.start(number.clone(), None);
        call.phone(Some(CallNow::Idle), false);
        assert!(call.is_starting(), "not yet");
        call.phone(Some(CallNow::Ringing), true);
        assert!(call.caller().is_none(), "somebody else calls");
        call.phone(Some(CallNow::Talking), false);
        call.give_up();
        call.phone(None, false);
        assert_eq!(call.caller(), Some("0301234567"), "the connection blinks");
        call.phone(Some(CallNow::Idle), false);
        assert_eq!(call, none);
        call.start(number.clone(), None);
        call.late();
        assert!(!call.is_starting(), "another try is allowed");
        call.phone(Some(CallNow::Talking), false);
        assert!(call.is_up(), "the phone had asked for the SIM card");
        call.start(number, None);
        call.give_up();
        assert_eq!(call, none);
    }
}
