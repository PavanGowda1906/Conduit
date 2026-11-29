//! One-time-code extraction. Deterministic, keyword-gated, 4-8 ASCII digits.
//!
//! A code is only reported when the text mentions a code-like keyword ("code", "OTP",
//! "verification", ...). Candidates are standalone digit runs (optionally one `123-456` /
//! `123 456` split). Amounts, decimals, phone numbers, dates and times are rejected. The candidate
//! closest to a keyword wins; ties go to the earlier one.

const KEYWORDS: &[&str] = &[
    "otp",
    "code",
    "verification",
    "verify",
    "passcode",
    "password",
    "pin",
    "one-time",
    "one time",
    "2fa",
    "two-factor",
    "security",
    "authentication",
    "login",
    "log in",
    "sign in",
    "sign-in",
    "token",
    "código",
    "codigo",
    "验证码",
];

/// Keywords further than this many characters from a code do not count.
const MAX_DISTANCE: usize = 120;
const CURRENCY: &[char] = &['$', '€', '£', '₹', '¥', '₩', '₽', '¢'];
const CURRENCY_WORDS: &[&str] = &["rs", "rs.", "inr", "usd", "eur", "gbp"];

struct Candidate {
    start: usize,
    end: usize,
    digits: String,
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
            .map(|&(ks, ke)| if ke <= cand.start { cand.start - ke } else { ks.saturating_sub(cand.end) })
            .min()
            .unwrap_or(usize::MAX);
        if dist > MAX_DISTANCE {
            continue;
        }
        if best.as_ref().map_or(true, |(d, _)| dist < *d) {
            best = Some((dist, cand));
        }
    }
    best.map(|(_, c)| c.digits)
}

fn keyword_spans(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for kw in KEYWORDS {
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
            let before_ok = !ascii || i == 0 || !chars[i - 1].is_alphanumeric();
            // Allow a plural "s" ("codes"), nothing else glued on ("pinned", "tokenize").
            let after_ok = !ascii
                || end == chars.len()
                || !chars[end].is_alphanumeric()
                || (chars[end] == 's' && (end + 1 == chars.len() || !chars[end + 1].is_alphanumeric()));
            if before_ok && after_ok {
                out.push((i, end));
            }
        }
    }
    out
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
        ];
        for (title, text) in cases {
            assert_eq!(extract_otp(title, text), None, "{text}");
        }
    }
}
