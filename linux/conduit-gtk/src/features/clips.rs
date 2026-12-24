//! What went over the clipboard lately, in memory only: the Clipboard page's model.
//!
//! A [`Clip`] is one text or image with where it came from. [`Clips`] keeps the last few that
//! passed between the phone and this computer, at most [`MAX_CLIPS`], [`MAX_BYTES`] and [`MAX_AGE_MS`].
//! Nothing here is written to disk or logged; `Debug` shows sizes, and a dropped clip is overwritten.
//!
//! [`classify`] decides what may be shown: one-time codes and whatever looks like a password, a key or
//! a card number is masked on screen ([`Clip::preview`]). It can still be copied and sent.

use crate::features::clipboard::Payload;
use crate::features::notifications::{mask_code, mask_code_in};
use conduit_platform::clipboard::ClipDigest;
use std::collections::VecDeque;
use std::rc::Rc;
use zeroize::Zeroize;

/// Most clips kept.
pub const MAX_CLIPS: usize = 20;
/// Most bytes kept, images included.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Clips older than this are dropped.
pub const MAX_AGE_MS: i64 = 60 * 60_000;
/// Longest text shown.
const PREVIEW_CHARS: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Phone,
    Here,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    Text,
    Link,
    /// A one-time code: masked, never synced by itself.
    Code,
    /// Looks like a password, a key or a card number: masked.
    Secret,
    Image,
}

impl ClipKind {
    /// Its content never shows on screen by itself.
    pub fn is_masked(self) -> bool {
        matches!(self, ClipKind::Code | ClipKind::Secret)
    }
}

pub struct Clip {
    pub id: u64,
    pub from: Side,
    pub at_ms: i64,
    pub kind: ClipKind,
    payload: Payload,
}

impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Clip({:?}, {:?}, {:?})", self.from, self.kind, self.payload)
    }
}

impl Drop for Clip {
    fn drop(&mut self) {
        match &mut self.payload {
            Payload::Text(t) => t.zeroize(),
            Payload::Image { bytes, .. } => bytes.zeroize(),
        }
    }
}

impl Clip {
    pub fn new(id: u64, from: Side, at_ms: i64, private: bool, payload: Payload) -> Clip {
        let kind = match &payload {
            Payload::Image { .. } => ClipKind::Image,
            Payload::Text(_) if private => ClipKind::Code,
            Payload::Text(t) => classify(t),
        };
        Clip { id, from, at_ms, kind, payload }
    }

    pub fn payload(&self) -> &Payload {
        &self.payload
    }

    pub fn digest(&self) -> ClipDigest {
        self.payload.digest()
    }

    fn bytes(&self) -> usize {
        match &self.payload {
            Payload::Text(t) => t.len(),
            Payload::Image { bytes, .. } => bytes.len(),
        }
    }

    /// The text as it may appear on screen: codes and secrets masked, long texts cut.
    pub fn preview(&self) -> String {
        let t = match &self.payload {
            Payload::Image { .. } => return "Image".to_owned(),
            Payload::Text(t) => t.trim(),
        };
        match self.kind {
            ClipKind::Code => mask_code(t),
            ClipKind::Secret => "•".repeat(12),
            ClipKind::Link => plain_link(t),
            ClipKind::Text | ClipKind::Image => {
                let shown = match conduit_ffi::extract_otp(String::new(), t.to_owned()) {
                    Some(code) => mask_code_in(t, &code),
                    None => t.to_owned(),
                };
                cut(&shown)
            }
        }
    }

    /// "Text, 24 characters", "Image, 1.2 MB". Never content.
    pub fn describe(&self) -> String {
        let chars = |t: &str| match t.chars().count() {
            1 => "1 character".to_owned(),
            n => format!("{n} characters"),
        };
        match (&self.payload, self.kind) {
            (Payload::Image { bytes, .. }, _) => format!("Image, {}", crate::features::policy::format_bytes(bytes.len() as u64)),
            (Payload::Text(_), ClipKind::Code) => "One-time code, hidden".to_owned(),
            (Payload::Text(_), ClipKind::Secret) => "Looks like a password or key, hidden".to_owned(),
            (Payload::Text(_), ClipKind::Link) => "Link".to_owned(),
            (Payload::Text(t), _) => format!("Text, {}", chars(t)),
        }
    }
}

fn cut(t: &str) -> String {
    let mut out: String = t.chars().take(PREVIEW_CHARS).collect();
    if out.len() < t.len() {
        out.push('…');
    }
    out
}

/// A link without its query, fragment and user part: those often carry keys.
fn plain_link(t: &str) -> String {
    let rest = t.split_once("://").map_or(t, |(_, r)| r);
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (head, more) = (&rest[..end], end < rest.len());
    let host_end = head.find('/').unwrap_or(head.len());
    let host = head[..host_end].rsplit('@').next().unwrap_or_default();
    let path = &head[host_end..];
    let mut out = cut(&format!("{host}{}", if path == "/" { "" } else { path }));
    if more && !out.ends_with('…') {
        out.push_str("/…".trim_start_matches(if out.ends_with('/') { "/" } else { "" }));
    }
    out
}

/// What a text is, judged by its shape only.
pub fn classify(text: &str) -> ClipKind {
    let t = text.trim();
    let single = !t.is_empty() && !t.contains(char::is_whitespace);
    let lower = t.to_ascii_lowercase();
    if t.contains("-----BEGIN") && t.contains("PRIVATE KEY") {
        return ClipKind::Secret;
    }
    if single && (lower.starts_with("http://") || lower.starts_with("https://")) && t.len() > 8 {
        return ClipKind::Link;
    }
    if is_code(t) {
        return ClipKind::Code;
    }
    if is_card_number(t) || names_a_secret(&lower) || (single && is_password_like(t)) {
        return ClipKind::Secret;
    }
    ClipKind::Text
}

/// `482913`, `482 913`, `482-913`, `G-482913`: a code on its own.
fn is_code(t: &str) -> bool {
    let body = match t.split_once('-') {
        Some((p, r)) if p.len() <= 2 && !p.is_empty() && p.chars().all(|c| c.is_ascii_uppercase()) => r,
        _ => t,
    };
    let digits = body.chars().filter(char::is_ascii_digit).count();
    let seps = body.chars().filter(|c| matches!(c, ' ' | '-')).count();
    let split = |c: char| body.split(c).map(str::len).collect::<Vec<_>>();
    let even = seps == 0 || matches!(split(if body.contains(' ') { ' ' } else { '-' }).as_slice(), [3, 3] | [4, 4]);
    digits + seps == body.len() && seps <= 1 && even && (4..=8).contains(&digits) && !is_year(body)
}

fn is_year(t: &str) -> bool {
    t.len() == 4 && (t.starts_with("19") || t.starts_with("20"))
}

/// 13 to 19 digits, spaced or not, with a valid check digit.
fn is_card_number(t: &str) -> bool {
    if t.chars().any(|c| !c.is_ascii_digit() && c != ' ' && c != '-') {
        return false;
    }
    let digits: Vec<u32> = t.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| match i % 2 {
            1 if d * 2 > 9 => d * 2 - 9,
            1 => d * 2,
            _ => *d,
        })
        .sum();
    sum.is_multiple_of(10)
}

/// "password: …", "API_KEY=…": the text says so itself.
fn names_a_secret(lower: &str) -> bool {
    const NAMES: [&str; 9] = ["password", "passwd", "passphrase", "passwort", "secret", "api key", "api_key", "apikey", "access_token"];
    lower.lines().any(|l| {
        l.find([':', '=']).is_some_and(|i| {
            let (key, value) = (l[..i].trim(), l[i + 1..].trim());
            key.len() <= 48 && !value.is_empty() && NAMES.iter().any(|n| key.contains(n))
        })
    })
}

/// One word that reads like a generated password or a token.
fn is_password_like(t: &str) -> bool {
    const PREFIXES: [&str; 10] =
        ["ghp_", "gho_", "github_pat_", "glpat-", "sk-", "sk_live_", "AKIA", "eyJ", "xoxb-", "xoxp-"];
    let len = t.chars().count();
    if PREFIXES.iter().any(|p| t.starts_with(p)) && len >= 16 {
        return true;
    }
    if !(8..=256).contains(&len) || looks_ordinary(t) {
        return false;
    }
    let has = |f: fn(char) -> bool| t.chars().any(f);
    let (upper, lower, digit) = (has(|c| c.is_uppercase()), has(|c| c.is_lowercase()), has(|c| c.is_ascii_digit()));
    let symbol = has(|c| c.is_ascii_punctuation());
    match [upper, lower, digit, symbol].iter().filter(|b| **b).count() {
        4 => true,
        // "Platform4" is a word with a number; "aB3dE5fG7h" is not.
        3 => changes(t) >= 4,
        _ => len >= 32 && digit && changes(t) >= 6,
    }
}

/// An address, a path, a version, a domain or a file name.
fn looks_ordinary(t: &str) -> bool {
    let mail = t.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.contains('@'));
    let path = t.starts_with('/') || t.starts_with("~/") || t.starts_with("./") || t.contains("://");
    let dotted = t.rsplit_once('.').is_some_and(|(a, ext)| {
        !a.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric())
    }) && t.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'));
    let uuid = t.len() == 36 && t.split('-').map(str::len).eq([8, 4, 4, 4, 12]);
    mail || path || dotted || uuid
}

/// How often the kind of character changes along `t`.
fn changes(t: &str) -> usize {
    let kind = |c: char| match c {
        c if c.is_ascii_digit() => 0,
        c if c.is_uppercase() => 1,
        c if c.is_alphabetic() => 2,
        _ => 3,
    };
    t.chars().zip(t.chars().skip(1)).filter(|(a, b)| kind(*a) != kind(*b)).count()
}

/// The last clips, newest first.
#[derive(Debug, Default)]
pub struct Clips {
    list: VecDeque<Rc<Clip>>,
}

impl Clips {
    /// Puts `clip` first. The same content again moves up instead of appearing twice.
    pub fn push(&mut self, clip: Rc<Clip>) {
        let d = clip.digest();
        self.list.retain(|c| c.digest() != d);
        self.list.push_front(clip);
        self.list.truncate(MAX_CLIPS);
        let mut sum = 0;
        let fits = self.list.iter().take_while(|c| {
            sum += c.bytes();
            sum <= MAX_BYTES
        });
        let keep = fits.count();
        self.list.truncate(keep);
    }

    /// Drops what is too old. `true` when something went.
    pub fn expire(&mut self, now_ms: i64) -> bool {
        let had = self.list.len();
        self.list.retain(|c| now_ms - c.at_ms < MAX_AGE_MS);
        self.list.len() != had
    }

    pub fn remove(&mut self, id: u64) {
        self.list.retain(|c| c.id != id);
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn list(&self) -> Vec<Rc<Clip>> {
        self.list.iter().map(Rc::clone).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, at: i64, t: &str) -> Rc<Clip> {
        Rc::new(Clip::new(id, Side::Phone, at, false, Payload::Text(t.to_owned())))
    }

    #[test]
    fn codes_and_secrets_are_recognised_by_shape() {
        for t in ["482913", "482 913", "482-913", "G-482913", "4821", "1234 5678"] {
            assert_eq!(classify(t), ClipKind::Code, "{t}");
        }
        for t in [
            "Tr0ub4dor&3xY!",
            "aB3dE5fG7h",
            "ghp_0123456789abcdefABCDEF",
            "4111 1111 1111 1111",
            "password: hunter2",
            "API_KEY=abc",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc",
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        ] {
            assert_eq!(classify(t), ClipKind::Secret, "{t}");
        }
        for t in [
            "Platform 4, coach B, 18:25",
            "2026",
            "hello",
            "Platform4",
            "ana@example.com",
            "/home/me/Report_2026-Final.pdf",
            "Report_2026-Final.pdf",
            "Password reset instructions",
            "123e4567-e89b-12d3-a456-426614174000",
            "",
        ] {
            assert_eq!(classify(t), ClipKind::Text, "{t}");
        }
        assert_eq!(classify("https://example.com/a?token=1"), ClipKind::Link);
    }

    #[test]
    fn previews_never_show_codes_secrets_or_queries() {
        assert_eq!(text(1, 0, "482913").preview(), "48••••");
        assert!(!text(1, 0, "Tr0ub4dor&3xY!").preview().contains('T'));
        assert_eq!(text(1, 0, "https://me:pw@example.com/doc?key=abc").preview(), "example.com/doc/…");
        assert_eq!(text(1, 0, "https://example.com/").preview(), "example.com");
        let mail = text(1, 0, "Your sign-in code is 482913").preview();
        assert!(!mail.contains("482913") && mail.contains("48••••"), "{mail}");
        let private = Clip::new(1, Side::Here, 0, true, Payload::Text("ab12cd".into()));
        assert_eq!((private.kind, private.preview()), (ClipKind::Code, "ab••••".to_owned()));
        assert!(!format!("{:?}", text(1, 0, "482913")).contains("482913"));
        assert!(text(1, 0, &"x".repeat(900)).preview().chars().count() <= PREVIEW_CHARS + 1);
    }

    #[test]
    fn the_history_is_short_young_and_without_repeats() {
        let mut h = Clips::default();
        for i in 0..30 {
            h.push(text(i, i as i64, &format!("clip {i}")));
        }
        assert_eq!(h.list().len(), MAX_CLIPS);
        h.push(text(99, 40, "clip 25"));
        assert_eq!(h.list().len(), MAX_CLIPS);
        assert_eq!(h.list().first().map(|c| c.id), Some(99));
        assert!(!h.expire(MAX_AGE_MS + 9), "nothing is that old yet");
        assert!(h.expire(MAX_AGE_MS + 11));
        h.remove(99);
        assert!(h.list().iter().all(|c| c.id != 99));
        let big = |id| Rc::new(Clip::new(id, Side::Phone, 0, false, Payload::Image { mime: "image/png".into(), bytes: vec![id as u8; 7 << 20] }));
        h.clear();
        for i in 0..4 {
            h.push(big(i));
        }
        assert_eq!(h.list().len(), 2, "bounded by bytes");
        h.clear();
        assert!(h.is_empty());
    }
}
