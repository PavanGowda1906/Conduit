//! People from the phone's contacts, to call one from the computer. The computer sends what was typed and gets the few
//! that fit: the address book itself never leaves the phone, and nothing of it is kept or logged. A phone from before
//! this answers `404`.
//!
//! ```text
//! ContactsQuery  text str | limit u8       (no text: the ones marked as favourites)
//! ContactsFound  access u8 (0 allowed, 1 not) | count u8 | count × Contact
//! Contact        name str | number str | kind str | is_favourite bool
//!
//! contacts.find  ContactsQuery -> ContactsFound   (the user allows it on the phone, with a switch of its own)
//! ```

use crate::error::ProtocolError;
use crate::wire::{put_string, Reader};

pub const METHOD_CONTACTS_FIND: &str = "contacts.find";

const MAX_TEXT: usize = 200;
const MAX_NAME: usize = 480;
const MAX_NUMBER: usize = 160;
const MAX_KIND: usize = 240;
/// More than anybody reads in one go.
pub const MAX_CONTACTS: u8 = 50;

#[derive(Clone, PartialEq, Eq)]
pub struct ContactsQuery {
    pub text: String,
    pub limit: u8,
}

impl ContactsQuery {
    /// What somebody types or pastes is cut to what a name can be.
    pub fn new(text: &str, limit: u8) -> Self {
        let text = text.trim();
        let end = (0..=text.len().min(MAX_TEXT)).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0);
        Self { text: text[..end].to_owned(), limit: limit.clamp(1, MAX_CONTACTS) }
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::new();
        put_string(&mut out, &self.text, MAX_TEXT)?;
        out.push(self.limit);
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let found = Self { text: r.string(MAX_TEXT)?, limit: r.u8()? };
        r.finish_lenient();
        Ok(found)
    }
}

/// One number of a person. Somebody with two numbers is there twice.
#[derive(Clone, PartialEq, Eq)]
pub struct Contact {
    pub name: String,
    /// As people write it.
    pub number: String,
    /// "Mobile", "Work" or the user's own word, in the phone's language; may be empty.
    pub kind: String,
    pub is_favourite: bool,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ContactsFound {
    /// Switched on by the user on the phone, and allowed by Android.
    pub is_allowed: bool,
    pub people: Vec<Contact>,
}

impl ContactsFound {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let count = u8::try_from(self.people.len()).ok().filter(|n| *n <= MAX_CONTACTS).ok_or(ProtocolError::Malformed("too many contacts"))?;
        let mut out = vec![u8::from(!self.is_allowed), count];
        for c in &self.people {
            put_string(&mut out, &c.name, MAX_NAME)?;
            put_string(&mut out, &c.number, MAX_NUMBER)?;
            put_string(&mut out, &c.kind, MAX_KIND)?;
            out.push(c.is_favourite.into());
        }
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let (access, count) = (r.u8()?, r.u8()?);
        if count > MAX_CONTACTS {
            return Err(ProtocolError::Malformed("too many contacts"));
        }
        let mut people = Vec::with_capacity(count.into());
        for _ in 0..count {
            people.push(Contact {
                name: r.string(MAX_NAME)?,
                number: r.string(MAX_NUMBER)?,
                kind: r.string(MAX_KIND)?,
                is_favourite: r.bool()?,
            });
        }
        r.finish_lenient();
        Ok(Self { is_allowed: access == 0, people })
    }
}

/// So that no log line can carry a name or a number.
macro_rules! hidden {
    ($($t:ty: $what:expr),*) => {$(
        impl std::fmt::Debug for $t {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                let what: fn(&$t) -> String = $what;
                f.write_str(&what(self))
            }
        }
    )*};
}
hidden!(
    ContactsQuery: |q| format!("ContactsQuery({} characters)", q.text.chars().count()),
    Contact: |_| "Contact(…)".to_owned(),
    ContactsFound: |f| format!("ContactsFound(allowed {}, {} people)", f.is_allowed, f.people.len())
);

#[cfg(test)]
mod tests {
    use super::*;

    /// `testdata/contacts.hex`: one `name hex` per line, the same file the Kotlin codec test reads.
    fn golden(name: &str) -> String {
        include_str!("../testdata/contacts.hex")
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(' '))
            .unwrap_or_else(|| panic!("no {name}"))
            .to_owned()
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn sample() -> ContactsFound {
        let one = |name: &str, number: &str, kind: &str, is_favourite| Contact {
            name: name.into(),
            number: number.into(),
            kind: kind.into(),
            is_favourite,
        };
        ContactsFound { is_allowed: true, people: vec![one("Ana Torres", "+34 600 000 001", "Mobile", true), one("आशा", "555-0102", "", false)] }
    }

    #[test]
    fn golden_bytes_match_the_phone() {
        let query = ContactsQuery::new("  añ ", 20);
        assert_eq!(hex(&query.encode().unwrap()), golden("query"));
        assert_eq!(ContactsQuery::decode(&query.encode().unwrap()).unwrap(), query);
        assert_eq!(hex(&sample().encode().unwrap()), golden("found"));
        assert_eq!(ContactsFound::decode(&sample().encode().unwrap()).unwrap(), sample());
        let refused = ContactsFound::default();
        assert_eq!(hex(&refused.encode().unwrap()), golden("refused"));
        assert_eq!(ContactsFound::decode(&refused.encode().unwrap()).unwrap(), refused);
    }

    #[test]
    fn long_text_is_cut_between_letters() {
        let q = ContactsQuery::new(&"é".repeat(150), 0);
        assert_eq!((q.text.len(), q.limit), (200, 1));
        assert_eq!(ContactsQuery::new(&"आ".repeat(100), 255).text.chars().count(), 66);
        assert!(ContactsQuery::new(" ", 5).text.is_empty());
    }

    #[test]
    fn a_reply_is_bounded_and_may_say_more_later() {
        let mut bytes = sample().encode().unwrap();
        bytes.push(9);
        assert_eq!(ContactsFound::decode(&bytes).unwrap(), sample());
        assert!(ContactsFound::decode(&bytes[..bytes.len() - 3]).is_err());
        assert!(ContactsFound::decode(&[0, MAX_CONTACTS + 1]).is_err());
        let many = ContactsFound { is_allowed: true, people: vec![sample().people[0].clone(); 51] };
        assert!(many.encode().is_err());
    }

    #[test]
    fn nothing_of_it_shows_in_a_log() {
        let said = format!("{:?} {:?} {:?}", ContactsQuery::new("Ana", 5), sample(), sample().people);
        for secret in ["Ana", "Torres", "600", "Mobile", "आशा"] {
            assert!(!said.contains(secret), "{secret}");
        }
    }
}
