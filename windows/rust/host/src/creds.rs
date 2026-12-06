//! The pairing credentials: Windows Credential Manager, the Secret Service on Linux (KWallet,
//! GNOME Keyring, KeePassXC), or the macOS Keychain for development.
//!
//! The entry is distinct from the Conduit Mac app's (`com.conduit.mac.session`), so developing
//! this app on a Mac never touches the Mac app's pairing.
//!
//! Payload (little-endian): magic `CNDW`, version `1`, then `u16 len + bytes` for: session key
//! (>= 16), peer id (UTF-8, non-empty), device name, last LAN host, USB serial. Empty = none.

use zeroize::{Zeroize, Zeroizing};

#[cfg(target_os = "linux")]
pub const SERVICE: &str = "com.conduit.linux.session";
#[cfg(not(target_os = "linux"))]
pub const SERVICE: &str = "com.conduit.windows.session";
pub const ACCOUNT: &str = "paired-device";
const MAGIC: &[u8; 4] = b"CNDW";
const VERSION: u8 = 1;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CredError {
    #[error("credential store: {0}")]
    Store(String),
    #[error("stored pairing is unreadable")]
    Corrupt,
    #[error("invalid credentials: {0}")]
    Invalid(&'static str),
}

/// Paired phone. `Debug` never prints the key.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub session_key: Zeroizing<Vec<u8>>,
    pub peer_id: String,
    pub device_name: String,
    pub last_lan_host: Option<String>,
    /// adb serial of the phone, learnt when pairing over USB; pins every adb call to it.
    pub usb_serial: Option<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("peer_id", &short_peer(&self.peer_id))
            .field("device_name", &self.device_name)
            .field("has_lan_host", &self.last_lan_host.is_some())
            .field("has_usb_serial", &self.usb_serial.is_some())
            .finish_non_exhaustive()
    }
}

/// `first8…last4`, as the Mac app shows it.
pub fn short_peer(peer: &str) -> String {
    let chars: Vec<char> = peer.chars().collect();
    if chars.len() <= 12 {
        return peer.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

fn put(out: &mut Vec<u8>, field: &[u8]) -> Result<(), CredError> {
    let len = u16::try_from(field.len()).map_err(|_| CredError::Invalid("field too long"))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(field);
    Ok(())
}

fn take<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], CredError> {
    if buf.len() < 2 {
        return Err(CredError::Corrupt);
    }
    let len = usize::from(u16::from_le_bytes([buf[0], buf[1]]));
    if buf.len() < 2 + len {
        return Err(CredError::Corrupt);
    }
    let field = &buf[2..2 + len];
    *buf = &buf[2 + len..];
    Ok(field)
}

fn text(b: &[u8]) -> Result<String, CredError> {
    String::from_utf8(b.to_vec()).map_err(|_| CredError::Corrupt)
}

fn opt(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

impl Credentials {
    pub fn validate(&self) -> Result<(), CredError> {
        if self.session_key.len() < 16 {
            return Err(CredError::Invalid("session key shorter than 16 bytes"));
        }
        if self.peer_id.is_empty() {
            return Err(CredError::Invalid("empty peer id"));
        }
        Ok(())
    }

    /// The caller must not keep the returned buffer longer than needed (it is zeroized on drop).
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, CredError> {
        self.validate()?;
        let mut out = Zeroizing::new(Vec::with_capacity(64 + self.session_key.len()));
        out.extend_from_slice(MAGIC);
        out.push(VERSION);
        put(&mut out, &self.session_key)?;
        put(&mut out, self.peer_id.as_bytes())?;
        put(&mut out, self.device_name.as_bytes())?;
        put(&mut out, self.last_lan_host.as_deref().unwrap_or("").as_bytes())?;
        put(&mut out, self.usb_serial.as_deref().unwrap_or("").as_bytes())?;
        Ok(out)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, CredError> {
        if buf.len() < 5 || &buf[..4] != MAGIC || buf[4] != VERSION {
            return Err(CredError::Corrupt);
        }
        let mut rest = &buf[5..];
        let key = Zeroizing::new(take(&mut rest)?.to_vec());
        let creds = Self {
            session_key: key,
            peer_id: text(take(&mut rest)?)?,
            device_name: text(take(&mut rest)?)?,
            last_lan_host: opt(text(take(&mut rest)?)?),
            usb_serial: opt(text(take(&mut rest)?)?),
        };
        if !rest.is_empty() {
            return Err(CredError::Corrupt);
        }
        creds.validate().map_err(|_| CredError::Corrupt)?;
        Ok(creds)
    }
}

fn entry() -> Result<keyring::Entry, CredError> {
    keyring::Entry::new(SERVICE, ACCOUNT).map_err(|e| CredError::Store(e.to_string()))
}

/// The saved pairing, or `None` when not paired.
pub fn load() -> Result<Option<Credentials>, CredError> {
    match entry()?.get_secret() {
        Ok(mut bytes) => {
            let parsed = Credentials::decode(&bytes);
            bytes.zeroize();
            parsed.map(Some)
        }
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(CredError::Store(e.to_string())),
    }
}

pub fn save(creds: &Credentials) -> Result<(), CredError> {
    let payload = creds.encode()?;
    entry()?.set_secret(&payload).map_err(|e| CredError::Store(e.to_string()))
}

/// Forgets the pairing (local only, like the Mac app's Unpair).
pub fn delete() -> Result<(), CredError> {
    match entry()?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(CredError::Store(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Credentials {
        Credentials {
            session_key: Zeroizing::new((0u8..32).collect()),
            peer_id: "5eed5eed0123456789abcdef".into(),
            device_name: "V2503".into(),
            last_lan_host: Some("192.168.1.20".into()),
            usb_serial: Some("10BF910GQJ0046D".into()),
        }
    }

    #[test]
    fn roundtrips_with_and_without_optionals() {
        let c = sample();
        assert_eq!(Credentials::decode(&c.encode().expect("enc")).expect("dec"), c);
        let mut bare = sample();
        bare.last_lan_host = None;
        bare.usb_serial = None;
        assert_eq!(Credentials::decode(&bare.encode().expect("enc")).expect("dec"), bare);
    }

    #[test]
    fn rejects_bad_payloads() {
        let good = sample().encode().expect("enc").to_vec();
        assert_eq!(Credentials::decode(&good[..good.len() - 1]), Err(CredError::Corrupt));
        let mut extra = good.clone();
        extra.push(0);
        assert_eq!(Credentials::decode(&extra), Err(CredError::Corrupt));
        let mut magic = good.clone();
        magic[0] = b'X';
        assert_eq!(Credentials::decode(&magic), Err(CredError::Corrupt));
        // The Mac app's format (CNDT) is not accepted.
        let mut mac = good;
        mac[..4].copy_from_slice(b"TDNC");
        assert_eq!(Credentials::decode(&mac), Err(CredError::Corrupt));
        let mut short = sample();
        short.session_key = Zeroizing::new(vec![1; 8]);
        assert!(short.encode().is_err());
    }

    #[test]
    fn debug_hides_the_key() {
        let d = format!("{:?}", sample());
        assert!(!d.contains("session_key"));
        assert!(d.contains("5eed5eed…cdef"));
    }

    #[test]
    fn shortens_peer_ids() {
        assert_eq!(short_peer("abc"), "abc");
        assert_eq!(short_peer("0123456789abcdef"), "01234567…cdef");
    }
}
