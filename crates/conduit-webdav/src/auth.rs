//! Per-server HTTP Basic credentials. The password is a random 32-byte token (64 hex chars)
//! generated at start; it is held in memory only and redacted from `Debug`.

use std::fmt;
use std::io;

pub const USERNAME: &str = "conduit";
pub const REALM_HEADER: &str = "Basic realm=\"Conduit\", charset=\"UTF-8\"";

#[derive(Clone)]
pub struct Credentials {
    token: String,
    /// `conduit:<token>`, the decoded form of a valid `Authorization: Basic` value.
    expected: Vec<u8>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credentials(<redacted>)")
    }
}

impl Credentials {
    pub fn generate() -> io::Result<Self> {
        let mut raw = [0u8; 32];
        getrandom::getrandom(&mut raw).map_err(|_| io::Error::other("random source unavailable"))?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self::from_token(token))
    }

    pub fn from_token(token: String) -> Self {
        let expected = format!("{USERNAME}:{token}").into_bytes();
        Self { token, expected }
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    /// Checks an `Authorization` header value in constant time (with respect to its content).
    pub fn verify(&self, header: Option<&str>) -> bool {
        let Some(h) = header.map(str::trim) else { return false };
        let Some((scheme, value)) = h.split_once(' ') else { return false };
        if !scheme.eq_ignore_ascii_case("basic") {
            return false;
        }
        let Some(decoded) = base64_decode(value.trim()) else { return false };
        constant_time_eq(&decoded, &self.expected)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    // Length is not secret (the token length is fixed and public); content comparison does not
    // short-circuit.
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Standard base64 (RFC 4648 §4), padding optional; `None` on any invalid input.
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    }
    let bytes = s.trim_end_matches('=').as_bytes();
    if s.len() - bytes.len() > 2 || bytes.len() % 4 == 1 || bytes.len() > 4096 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) fn basic_header(user: &str, pass: &str) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let raw = format!("{user}:{pass}");
    let mut out = String::new();
    for c in raw.as_bytes().chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    format!("Basic {out}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_distinct_hex_tokens() {
        let a = Credentials::generate().expect("a");
        let b = Credentials::generate().expect("b");
        assert_eq!(a.token().len(), 64);
        assert!(a.token().bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a.token(), b.token());
        assert!(!format!("{a:?}").contains(a.token()));
    }

    #[test]
    fn verifies_basic_headers() {
        let c = Credentials::from_token("s3cret".into());
        assert!(c.verify(Some(&basic_header("conduit", "s3cret"))));
        assert!(c.verify(Some("basic Y29uZHVpdDpzM2NyZXQ=")));
        assert!(c.verify(Some("Basic Y29uZHVpdDpzM2NyZXQ")), "padding optional");
        assert!(!c.verify(None));
        assert!(!c.verify(Some(&basic_header("conduit", "s3creT"))));
        assert!(!c.verify(Some(&basic_header("admin", "s3cret"))));
        assert!(!c.verify(Some(&basic_header("conduit", "s3cret2"))));
        assert!(!c.verify(Some("Bearer s3cret")));
        assert!(!c.verify(Some("Basic !!!")));
        assert!(!c.verify(Some("Basic")));
    }

    #[test]
    fn base64_rejects_malformed() {
        assert_eq!(base64_decode("YQ==").as_deref(), Some(&b"a"[..]));
        assert_eq!(base64_decode("YWJj").as_deref(), Some(&b"abc"[..]));
        assert!(base64_decode("Y").is_none());
        assert!(base64_decode("YQ===").is_none());
        assert!(base64_decode("Y Q=").is_none());
    }
}
