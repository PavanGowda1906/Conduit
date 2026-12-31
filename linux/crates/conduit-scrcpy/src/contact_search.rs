//! Finding people by name in "Call a number" (the Mac app's `ContactSearch.swift`): the phone looks, a moment after the
//! last key, and sends the few that fit. Enter first picks somebody, and only then calls. Memory only, never logged.

use crate::dial::PhoneNumber;
use std::time::Duration;

/// One number of a person in the phone's contacts.
#[derive(Clone, PartialEq, Eq)]
pub struct ContactMatch {
    pub name: String,
    pub kind: String,
    pub is_favourite: bool,
    pub number: PhoneNumber,
}

/// So that no log line can carry a name or a number.
impl std::fmt::Debug for ContactMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ContactMatch(…)")
    }
}

impl ContactMatch {
    /// `None`: nothing that can be called from here.
    pub fn new(name: &str, number: &str, kind: &str, is_favourite: bool) -> Option<Self> {
        // The way some countries write a number looks like a date.
        let bare = || number.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect::<String>();
        let number = PhoneNumber::parse(number).or_else(|| PhoneNumber::parse(&bare()))?;
        (!name.is_empty()).then(|| Self { name: name.to_owned(), kind: kind.to_owned(), is_favourite, number })
    }

    pub fn line(&self) -> String {
        if self.kind.is_empty() {
            self.number.shown().to_owned()
        } else {
            format!("{} · {}", self.kind, self.number.shown())
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    People(Vec<ContactMatch>),
    /// The user hasn't switched it on, on the phone.
    NotAllowed,
    /// The app on the phone doesn't know this yet.
    TooOld,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Enter {
    Pick(ContactMatch),
    Call,
    Nothing,
}

#[derive(Default)]
pub struct ContactSearch {
    answer: Option<Answer>,
    selected: Option<usize>,
    picked: Option<ContactMatch>,
    /// What the phone was asked for last, and what `answer` belongs to.
    asked: Option<String>,
    answered: Option<String>,
}

impl ContactSearch {
    /// After the last key.
    pub const PAUSE: Duration = Duration::from_millis(250);
    pub const LIMIT: u8 = 20;
    /// For the answer on the phone.
    pub const PATIENCE: Duration = Duration::from_secs(60);

    pub const FIELD: &'static str = "Name or number";
    pub const ALLOW_TITLE: &'static str = "Find people by name";
    pub const ALLOW_DETAIL: &'static str = "Your phone asks you first. It then sends only the few that fit, and nothing is saved here.";
    pub const ALLOW: &'static str = "Allow on the phone";
    pub const ASKING: &'static str = "Answer the question on your phone";
    pub const BY_HAND: &'static str = "On the phone, open Conduit › Settings › Calls and turn on “Contacts for calls”";

    pub fn answer(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }

    pub fn people(&self) -> &[ContactMatch] {
        match &self.answer {
            Some(Answer::People(p)) => p,
            _ => &[],
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn asked(&self) -> Option<&str> {
        self.asked.as_deref()
    }

    /// What to ask the phone now that `text` is in the field; `None`: nothing new.
    pub fn typed(&mut self, text: &str) -> Option<String> {
        if self.picked.as_ref().is_some_and(|p| p.number.shown() == text) {
            return None;
        }
        self.picked = None;
        let query = text.trim();
        if self.asked.as_deref() == Some(query) {
            return None;
        }
        self.asked = Some(query.to_owned());
        (!matches!(self.answer, Some(Answer::NotAllowed | Answer::TooOld))).then(|| query.to_owned())
    }

    /// Only the newest question counts. Whether it did.
    pub fn answered(&mut self, answer: Answer, query: &str) -> bool {
        if self.asked.as_deref() != Some(query) || self.picked.is_some() {
            return false;
        }
        self.answer = Some(answer);
        self.answered = Some(query.to_owned());
        // Enter calls a number that was typed in full. Somebody it also fits has to be chosen.
        let is_open = self.people().is_empty() || query.is_empty() || PhoneNumber::parse(query).is_some();
        self.selected = (!is_open).then_some(0);
        true
    }

    pub fn step(&mut self, step: isize) {
        let Some(last) = self.people().len().checked_sub(1) else { return };
        self.picked = None;
        self.selected = Some(match self.selected {
            Some(at) => at.saturating_add_signed(step).min(last),
            None if step > 0 => 0,
            None => last,
        });
    }

    /// Enter, with `text` in the field.
    pub fn enter(&self, text: &str) -> Enter {
        let chosen = self.selected.filter(|_| self.picked.is_none()).and_then(|i| self.people().get(i));
        match chosen {
            // Not somebody from the list before the last key.
            Some(p) if self.answered == self.asked => Enter::Pick(p.clone()),
            Some(_) => Enter::Nothing,
            None if PhoneNumber::parse(text).is_some() => Enter::Call,
            None => Enter::Nothing,
        }
    }

    /// Its number belongs in the field then.
    pub fn pick(&mut self, person: ContactMatch) {
        self.selected = self.people().iter().position(|p| *p == person);
        self.picked = Some(person);
    }

    /// Who has the number that is about to be called.
    pub fn name_of(&self, number: &PhoneNumber) -> Option<String> {
        let has = |p: &&ContactMatch| p.number.dial() == number.dial();
        if let Some(p) = self.picked.as_ref().filter(has) {
            return Some(p.name.clone());
        }
        let mut names: Vec<&str> = self.people().iter().filter(has).map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        match names[..] {
            [one] => Some(one.to_owned()),
            _ => None,
        }
    }

    /// In place of the list.
    pub fn hint(&self, text: &str) -> Option<&'static str> {
        let is_number = PhoneNumber::parse(text).is_some();
        match self.answer.as_ref()? {
            Answer::TooOld => Some("To find people by name, update Conduit on your phone."),
            Answer::Failed if !is_number => Some("The phone didn't answer. You can type the number."),
            Answer::People(p) if p.is_empty() && text.trim().is_empty() => Some("Type a name or a number"),
            Answer::People(p) if p.is_empty() && !is_number => Some("Nobody found"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(name: &str, number: &str) -> ContactMatch {
        ContactMatch::new(name, number, "", false).expect("somebody")
    }

    fn number(text: &str) -> PhoneNumber {
        PhoneNumber::parse(text).expect("a number")
    }

    #[test]
    fn somebody_who_cant_be_called_from_here_is_not_listed() {
        assert!(ContactMatch::new("Voicemail", "*86", "", false).is_none());
        assert!(ContactMatch::new("", "555 0102", "", false).is_none());
        let ana = ContactMatch::new("Ana", "+34 600 000 001", "Mobile", false).expect("somebody");
        assert_eq!(ana.line(), "Mobile · +34 600 000 001");
        assert_eq!(one("Ana", "12-34-5678").number.dial(), "12345678", "written like a date");
        assert!(!format!("{ana:?}").contains("Ana"));
    }

    #[test]
    fn only_the_newest_answer_counts() {
        let mut s = ContactSearch::default();
        assert_eq!(s.typed("").as_deref(), Some(""), "the favourites");
        assert_eq!(s.typed("a").as_deref(), Some("a"));
        assert_eq!(s.typed("an ").as_deref(), Some("an"));
        assert_eq!(s.typed("an"), None, "asked already");
        assert!(!s.answered(Answer::People(vec![one("Abe", "555 0101")]), "a"));
        assert!(s.answered(Answer::People(vec![one("Ana", "555 0102")]), "an"));
        assert_eq!((s.people().len(), s.selected()), (1, Some(0)));
    }

    #[test]
    fn enter_picks_first_and_only_then_calls() {
        let (ana, ben) = (one("Ana", "555 0102"), one("Anan", "555 0103"));
        let mut s = ContactSearch::default();
        s.typed("an");
        assert_eq!(s.enter("an"), Enter::Nothing, "nobody is there yet");
        s.answered(Answer::People(vec![ana.clone(), ben.clone()]), "an");
        s.step(1);
        assert_eq!(s.enter("an"), Enter::Pick(ben));
        s.typed("ana");
        assert_eq!(s.enter("ana"), Enter::Nothing, "the list is from before the last key");
        s.answered(Answer::People(vec![ana.clone()]), "ana");
        s.pick(ana.clone());
        assert_eq!(s.typed(ana.number.shown()), None, "its own number is in the field");
        assert_eq!(s.enter(ana.number.shown()), Enter::Call);
        assert_eq!(s.name_of(&ana.number).as_deref(), Some("Ana"));
        assert_eq!(s.typed("555 01").as_deref(), Some("555 01"));
    }

    #[test]
    fn a_typed_number_is_called_as_before() {
        let mut s = ContactSearch::default();
        s.typed("5550102");
        assert_eq!(s.enter("5550102"), Enter::Call, "without waiting for the phone");
        s.answered(Answer::People(vec![one("Ana", "555 0102 33")]), "5550102");
        assert_eq!((s.selected(), s.enter("5550102")), (None, Enter::Call));
        s.step(1);
        assert!(matches!(s.enter("5550102"), Enter::Pick(_)));
    }

    #[test]
    fn the_arrows_stay_in_the_list() {
        let mut s = ContactSearch::default();
        s.step(1);
        assert_eq!(s.selected(), None);
        s.typed("");
        s.answered(Answer::People(vec![one("Ana", "555 0102"), one("Ben", "555 0103")]), "");
        assert_eq!(s.selected(), None, "favourites: nobody is chosen by opening the window");
        s.step(-1);
        assert_eq!(s.selected(), Some(1));
        s.step(1);
        assert_eq!(s.selected(), Some(1));
    }

    #[test]
    fn a_phone_that_may_not_or_can_not_is_asked_once() {
        for answer in [Answer::NotAllowed, Answer::TooOld] {
            let mut s = ContactSearch::default();
            s.typed("");
            s.answered(answer, "");
            assert_eq!((s.typed("an"), s.asked()), (None, Some("an")));
            assert_eq!(s.enter("5550102"), Enter::Call);
        }
    }

    #[test]
    fn two_people_with_one_number_are_not_mixed_up() {
        let mut s = ContactSearch::default();
        s.typed("555");
        s.answered(Answer::People(vec![one("Ana", "555 0102"), one("Ben", "555 0102")]), "555");
        assert_eq!(s.name_of(&number("5550102")), None);
        s.pick(one("Ben", "555 0102"));
        assert_eq!(s.name_of(&number("5550102")).as_deref(), Some("Ben"));
    }
}
