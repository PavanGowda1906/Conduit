//! One-time-code extraction. Deterministic, keyword-gated, 4-8 ASCII digits.
//!
//! A code is only reported when the text mentions a code-like keyword. Strong keywords ("code",
//! "OTP", "verification", ...) count within [`MAX_DISTANCE`] characters. Weak keywords ("PIN",
//! "security", "login", "password", "token", "sign in") also name things that are not codes
//! (postcodes, updates, phone lines), so they count only within [`WEAK_DISTANCE`] characters and
//! only when linked to the digits ("PIN: 4821", "PIN is 4821", "4821 is your PIN").
//! "code" may end a longer word ("Bestätigungscode") unless that word is a known non-OTP code
//! ("postcode", "barcode", ...). Candidates are standalone digit runs (optionally one `123-456` /
//! `123 456` split). Amounts, decimals, phone numbers, dates, times, year-like `19xx` / `20xx`
//! runs and numbers after "call" / "dial" are rejected. The candidate closest to an accepting
//! keyword wins; ties go to the earlier one.

/// Keywords that on their own say "this message carries a one-time code".
const STRONG_KEYWORDS: &[&str] = &[
    "otp",
    "code",
    "verification",
    "verify",
    "passcode",
    "one-time",
    "one time",
    "2fa",
    "two-factor",
    "authentication",
    "código",
    "codigo",
    "验证码",
];

/// Keywords that also appear next to postcodes, years and phone numbers.
const WEAK_KEYWORDS: &[&str] = &["pin", "security", "login", "log in", "password", "token", "sign in", "sign-in"];

/// Words ending in "code" that are not one-time codes.
const NON_OTP_CODE_PREFIXES: &[&str] = &[
    "post", "zip", "bar", "qr", "promo", "pin", "area", "country", "en", "de", "re", "uni", "source", "coupon",
    "voucher", "discount", "gift", "swift", "dress", "short",
];

/// Strong keywords further than this many characters from a code do not count.
const MAX_DISTANCE: usize = 120;
/// Weak keywords must be this close (in characters) to the code.
const WEAK_DISTANCE: usize = 12;
const CURRENCY: &[char] = &['$', '€', '£', '₹', '¥', '₩', '₽', '¢'];
const CURRENCY_WORDS: &[&str] = &["rs", "rs.", "inr", "usd", "eur", "gbp"];
const CALL_WORDS: &[&str] = &["call", "dial"];

struct Candidate {
    start: usize,
    end: usize,
    digits: String,
}

#[derive(Clone, Copy)]
struct Keyword {
    start: usize,
    end: usize,
    strong: bool,
}

/// Extract a likely one-time code from a notification's title and text.
pub fn extract_otp(title: &str, text: &str) -> Option<String> {
    let chars: Vec<char> = format!("{title}\n{text}").chars().flat_map(char::to_lowercase).collect();
    let keywords = keyword_spans(&chars);
    if keywords.is_empty() {
        return None;
    }
    let mut best: Option<(usize, Candidate)> = None;
    for cand in candidates(&chars) {
        let dist = keywords
            .iter()
            .filter_map(|k| accepts(&chars, k, &cand))
            .min()
            .unwrap_or(usize::MAX);
        if dist == usize::MAX {
            continue;
        }
        if best.as_ref().map_or(true, |(d, _)| dist < *d) {
            best = Some((dist, cand));
        }
    }
    best.map(|(_, c)| c.digits)
}

/// Distance from keyword `k` to `cand` in characters, if the keyword vouches for it.
fn accepts(chars: &[char], k: &Keyword, cand: &Candidate) -> Option<usize> {
    let before = k.end <= cand.start;
    let dist = if before { cand.start - k.end } else { k.start.saturating_sub(cand.end) };
    if k.strong {
        return (dist <= MAX_DISTANCE).then_some(dist);
    }
    if dist > WEAK_DISTANCE {
        return None;
    }
    let gap: String = if before { chars[k.end..cand.start].iter().collect() } else { chars[cand.end..k.start].iter().collect() };
    let linked_punct = gap.contains(':') || gap.contains('=');
    let words: Vec<&str> = gap.split(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '-')).filter(|w| !w.is_empty()).collect();
    let linked = if before {
        // "PIN: 4821", "PIN = 4821", "PIN is 4821", "password is: 4821"
        (words.is_empty() && linked_punct) || words == ["is"]
    } else {
        // "4821 is your PIN", "4821 is the login PIN"
        matches!(words.as_slice(), ["is"] | ["is", "your"] | ["is", "the"])
    };
    linked.then_some(dist)
}

fn keyword_spans(chars: &[char]) -> Vec<Keyword> {
    let mut out = Vec::new();
    let lists: [(&[&str], bool); 2] = [(STRONG_KEYWORDS, true), (WEAK_KEYWORDS, false)];
    for (list, strong) in lists {
        for kw in list {
            let k: Vec<char> = kw.chars().collect();
            if k.len() > chars.len() {
                continue;
            }
            for i in 0..=chars.len() - k.len() {
                if chars[i..i + k.len()] != k[..] {
                    continue;
                }
                let end = i + k.len();
                let ascii = kw.is_ascii();
                let before_ok = !ascii || i == 0 || !chars[i - 1].is_alphanumeric() || (*kw == "code" && code_suffix_ok(chars, i));
                // Allow a plural "s" ("codes"), nothing else glued on ("pinned", "tokenize").
                let after_ok = !ascii
                    || end == chars.len()
                    || !chars[end].is_alphanumeric()
                    || (chars[end] == 's' && (end + 1 == chars.len() || !chars[end + 1].is_alphanumeric()));
                if before_ok && after_ok {
                    out.push(Keyword { start: i, end, strong });
                }
            }
        }
    }
    out
}

/// "code" ending a compound word ("Bestätigungscode", "Sicherheitscode") still counts, except for
/// words that name other kinds of code ("postcode", "barcode", "promocode").
fn code_suffix_ok(chars: &[char], code_start: usize) -> bool {
    let word_start = chars[..code_start].iter().rposition(|c| !c.is_alphanumeric()).map_or(0, |p| p + 1);
    let prefix: String = chars[word_start..code_start].iter().collect();
    // Glued to digits ("A1code") is not a word.
    !prefix.chars().any(|c| c.is_ascii_digit()) && !NON_OTP_CODE_PREFIXES.contains(&prefix.as_str())
}

/// `19xx` / `20xx`: a year far more often than a code.
fn looks_like_year(digits: &str) -> bool {
    digits.len() == 4 && (digits.starts_with("19") || digits.starts_with("20"))
}

/// The digits are a phone number: right after "call" / "dial", or a grouped run ("1800 4190")
/// with "call" / "dial" among the three words before it ("call us on 1800 4190").
fn after_call_word(chars: &[char], start: usize, grouped: bool) -> bool {
    let prefix: String = chars[start.saturating_sub(24)..start].iter().collect();
    // Only whitespace may separate the word from the digits for the immediate case.
    if !prefix.ends_with(char::is_whitespace) {
        return false;
    }
    let mut words = prefix.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).rev();
    let last = words.next();
    let immediate = last.is_some_and(|w| CALL_WORDS.contains(&w)) && {
        let tail = prefix.trim_end();
        tail.ends_with(|c: char| c.is_alphanumeric())
    };
    immediate || (grouped && last.into_iter().chain(words.take(2)).any(|w| CALL_WORDS.contains(&w)))
}

fn digit_run(chars: &[char], from: usize) -> usize {
    chars[from..].iter().take_while(|c| c.is_ascii_digit()).count()
}

fn candidates(chars: &[char]) -> Vec<Candidate> {
    let n = chars.len();
    let at = |i: usize| chars.get(i).copied();
    let is_digit = |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(|c| c.is_ascii_digit());
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        if !chars[i].is_ascii_digit() || (i > 0 && chars[i - 1].is_alphanumeric()) {
            i += 1;
            continue;
        }
        let first = digit_run(chars, i);
        let mut end = i + first;
        let mut digits: String = chars[i..end].iter().collect();
        // One grouping separator: "123-456" / "123 456" / "1234 5678".
        if (3..=4).contains(&first) && matches!(at(end), Some(' ' | '-')) && is_digit(Some(end + 1)) {
            let second = digit_run(chars, end + 1);
            if (3..=4).contains(&second) {
                let after = end + 1 + second;
                if !at(after).is_some_and(|c| c.is_alphanumeric()) {
                    digits.extend(&chars[end + 1..after]);
                    end = after;
                }
            }
        }
        let next = i.max(end);
        if (4..=8).contains(&digits.len())
            && !at(end).is_some_and(|c| c.is_alphanumeric())
            && !looks_like_year(&digits)
            && !after_call_word(chars, i, end - i != digits.len())
            && !rejected_context(chars, i, end)
        {
            out.push(Candidate { start: i, end, digits });
        }
        i = next.max(i + 1);
    }
    out
}

/// Rejects amounts, decimals, phone numbers, ranges, dates and times around `chars[start..end]`.
fn rejected_context(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|i| chars[i]);
    let before2 = start.checked_sub(2).map(|i| chars[i]);
    let after = chars.get(end).copied();
    let after2 = chars.get(end + 1).copied();
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());

    if let Some(b) = before {
        if CURRENCY.contains(&b) || b == '+' || b == '#' {
            return true;
        }
        if matches!(b, '.' | ',' | '/' | ':' | '-') && digit(before2) {
            return true;
        }
        if b == ' ' && before2.is_some_and(|c| CURRENCY.contains(&c)) {
            return true;
        }
    }
    if let Some(a) = after {
        if a == '%' || CURRENCY.contains(&a) {
            return true;
        }
        if matches!(a, '.' | ',' | '/' | ':' | '-') && digit(after2) {
            return true;
        }
    }
    // "Rs 5000", "INR 1200", "USD 2500"
    let prefix: String = chars[start.saturating_sub(5)..start].iter().collect();
    let word = prefix.trim_end().rsplit(|c: char| !c.is_alphanumeric() && c != '.').next().unwrap_or("");
    CURRENCY_WORDS.contains(&word)
}

#[cfg(test)]
mod tests {
    use super::extract_otp;

    #[test]
    fn extracts_common_formats() {
        let cases = [
            ("Messages", "Your verification code is 482913.", "482913"),
            ("Bank", "Use OTP 4821 to log in. Do not share.", "4821"),
            ("Google", "G-731904 is your Google verification code.", "731904"),
            ("", "Your login code: 123-456", "123456"),
            ("", "Your code is 1234 5678", "12345678"),
            ("Sign in code", "88213045", "88213045"),
            ("", "Codes: 99887766 (valid 10 min)", "99887766"),
            ("", "验证码：902315，5分钟内有效", "902315"),
            ("", "Ihr Bestätigungscode lautet 482913", "482913"),
            ("Sicherheitscode", "731904", "731904"),
            ("Bank", "Your PIN: 7731", "7731"),
            ("", "Login PIN is 5521", "5521"),
            ("", "8312 is your login PIN", "8312"),
            ("", "Your password = 66104423", "66104423"),
            ("", "Enter this code on your phone: 482913", "482913"),
            ("", "Not you? Call us. Code 482913", "482913"),
            ("", "Code 482913. Questions? Call us", "482913"),
        ];
        for (title, text, want) in cases {
            assert_eq!(extract_otp(title, text).as_deref(), Some(want), "{text}");
        }
    }

    #[test]
    fn picks_the_code_nearest_a_keyword() {
        let text = "Order 55512 shipped. Your one-time code is 774411 for delivery.";
        assert_eq!(extract_otp("", text).as_deref(), Some("774411"));
    }

    #[test]
    fn rejects_non_codes() {
        let cases = [
            ("Chat", "See you at 1830 tomorrow"),                 // no keyword
            ("", "Your code is 123"),                              // too short
            ("", "Your code is 123456789"),                        // too long
            ("", "Payment code: $1250 received"),                  // currency
            ("", "Verification: Rs 5000 debited"),                 // currency word
            ("", "Code 12.3456 applied"),                          // decimal
            ("", "Call +14155550123 for your code"),               // phone number
            ("", "Security update on 12/05/2024"),                 // date
            ("", "Login at 12:3045"),                              // time-like
            ("", "Promo code SAVE2024NOW"),                        // glued to letters
            ("", "Your pinned message: 482913"),                   // "pinned" is not "pin"
            ("", "Parcel arrives at PIN 560034 today"),            // postal PIN, not linked
            ("", "Security update 2026 is ready"),                 // year, weak keyword
            ("", "New login. Call 1800 4190 if not you"),          // phone number after "call"
            ("", "Your code is 2024"),                             // year-like run
            ("", "Dial 4455 6677 to reach your code helpline"),    // phone number after "dial"
            ("", "For your code call us on 1800 4190"),            // grouped run after "call us on"
            ("", "Code help: call 55512345"),                      // run right after "call"
            ("", "Postcode 560034 is on file"),                    // "postcode" is not a code
            ("", "Use password 482913 and security 1234"),         // weak keywords, no link
            ("", "Login from Pune, 22 km away, 482913 steps"),     // weak keyword too far
        ];
        for (title, text) in cases {
            assert_eq!(extract_otp(title, text), None, "{text}");
        }
    }
}
