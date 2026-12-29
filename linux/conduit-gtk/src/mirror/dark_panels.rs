//! The phones an earlier mirror left dark, each under its own serial number (the Mac's `DarkPanels`).

use serde_json::{Map, Value};

const KEY: &str = "conduit.mirror.panelDark";
/// A phone whose number isn't known, or one noted before numbers were: whichever phone comes next.
const UNKNOWN: &str = "?";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DarkPanels(Vec<String>);

impl DarkPanels {
    /// Versions before this one stored a yes or no.
    pub fn load(extra: &Map<String, Value>) -> DarkPanels {
        DarkPanels(match extra.get(KEY) {
            Some(Value::Bool(true)) => vec![UNKNOWN.to_owned()],
            Some(Value::Array(list)) => list.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            _ => Vec::new(),
        })
    }

    pub fn save(&self, extra: &mut Map<String, Value>) {
        if self.is_empty() {
            extra.remove(KEY);
        } else {
            extra.insert(KEY.into(), self.0.clone().into());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn concerns(&self, number: Option<&str>) -> bool {
        self.0.iter().any(|p| p == UNKNOWN || p == number.unwrap_or(UNKNOWN))
    }

    pub fn set(&mut self, number: Option<&str>, dark: bool) {
        let phone = number.unwrap_or(UNKNOWN);
        // Known by now, or lit: the note without a number has done its work.
        if !dark || number.is_some() {
            self.0.retain(|p| p != phone && p != UNKNOWN);
        }
        if dark && !self.0.iter().any(|p| p == phone) {
            self.0.push(phone.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_left_dark_is_not_taken_for_another() {
        let mut d = DarkPanels::default();
        d.set(Some("A"), true);
        d.set(Some("A"), true);
        assert!(d.concerns(Some("A")) && !d.concerns(Some("B")) && !d.concerns(None));
        // The other one is lit: the first is still owed its light.
        d.set(Some("B"), false);
        assert!(d.concerns(Some("A")));
        let mut extra = Map::new();
        d.save(&mut extra);
        assert_eq!(DarkPanels::load(&extra), d);
        d.set(Some("A"), false);
        d.save(&mut extra);
        assert!(d.is_empty() && extra.is_empty());
    }

    #[test]
    fn a_note_without_a_number_counts_for_the_next_phone() {
        let old: Map<_, _> = [(KEY.to_owned(), Value::Bool(true))].into_iter().collect();
        let mut d = DarkPanels::load(&old);
        assert!(d.concerns(Some("A")) && d.concerns(None));
        d.set(Some("A"), true);
        assert!(d.concerns(Some("A")) && !d.concerns(Some("B")));
        d.set(None, true);
        d.set(Some("B"), false);
        assert!(d.concerns(Some("A")) && !d.concerns(Some("B")));
        let off: Map<_, _> = [(KEY.to_owned(), Value::Bool(false))].into_iter().collect();
        assert!(DarkPanels::load(&off).is_empty());
    }
}
