//! Binary codec for the pairing payload, byte-compatible with the macOS Keychain item
//! (`macos/Conduit/Helpers/PairingSecretPayload.swift`).
//!
//! Layout, all integers little-endian:
//!
//! ```text
//! u32 magic "CNDT" (0x434E4454) | u8 version (1 or 2)
//! u16 key_len  | key   (>= 16 bytes)
//! u16 peer_len | peer  (UTF-8, non-empty)
//! u16 name_len | name  (UTF-8, empty = no name)
//! v2 only: u16 host_len | host (UTF-8, legacy last LAN host)
//! ```
//!
//! [`encode`] writes v2 with an empty host (audit F-02: the host lives in settings, so a route
//! change never rewrites the secret). [`decode`] still returns a host an older build stored, so
//! the caller can move it to settings once. Every intermediate buffer that holds key bytes is a
//! `Zeroizing` buffer.

use zeroize::Zeroizing;

pub const MAGIC: u32 = 0x434E_4454;
pub const VERSION_V1: u8 = 1;
pub const VERSION_V2: u8 = 2;
pub const MIN_KEY_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CodecError {
    #[error("pairing payload is corrupted")]
    Corrupted,
    #[error("pairing key is too short")]
    TooShort,
}

/// A decoded payload. `Debug` prints lengths only.
#[derive(Clone)]
pub struct Decoded {
    pub session_key: Zeroizing<Vec<u8>>,
    pub peer_id: String,
    pub device_name: Option<String>,
    /// Host an older build kept in the payload; `None` for v1 and for every payload written now.
    pub legacy_lan_host: Option<String>,
}

impl std::fmt::Debug for Decoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoded")
            .field("session_key_len", &self.session_key.len())
            .field("peer_id_len", &self.peer_id.len())
            .field("has_device_name", &self.device_name.is_some())
            .field("has_legacy_lan_host", &self.legacy_lan_host.is_some())
            .finish()
    }
}

/// Encodes v2 with an empty host field. The returned buffer wipes itself on drop.
pub fn encode(session_key: &[u8], peer_id: &str, device_name: Option<&str>) -> Result<Zeroizing<Vec<u8>>, CodecError> {
    if session_key.len() < MIN_KEY_LEN {
        return Err(CodecError::TooShort);
    }
    let peer = peer_id.as_bytes();
    let name = device_name.unwrap_or("").as_bytes();
    let max = usize::from(u16::MAX);
    if peer.is_empty() || session_key.len() > max || peer.len() > max || name.len() > max {
        return Err(CodecError::Corrupted);
    }
    let mut out = Zeroizing::new(Vec::with_capacity(4 + 1 + 8 + session_key.len() + peer.len() + name.len()));
    out.extend_from_slice(&MAGIC.to_le_bytes());
    out.push(VERSION_V2);
    for field in [session_key, peer, name] {
        // Lengths were checked against u16::MAX above.
        out.extend_from_slice(&(field.len() as u16).to_le_bytes());
        out.extend_from_slice(field);
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], CodecError> {
        let end = self.offset.checked_add(count).ok_or(CodecError::Corrupted)?;
        let slice = self.data.get(self.offset..end).ok_or(CodecError::Corrupted)?;
        self.offset = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, CodecError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, CodecError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn field(&mut self) -> Result<&'a [u8], CodecError> {
        let len = usize::from(self.u16()?);
        self.take(len)
    }
}

/// Decodes a v1 or v2 payload. Trailing bytes, bad UTF-8 or an empty peer id are `Corrupted`.
pub fn decode(data: &[u8]) -> Result<Decoded, CodecError> {
    let mut r = Reader { data, offset: 0 };
    if r.u32()? != MAGIC {
        return Err(CodecError::Corrupted);
    }
    let version = r.u8()?;
    if version != VERSION_V1 && version != VERSION_V2 {
        return Err(CodecError::Corrupted);
    }
    let key_len = usize::from(r.u16()?);
    if key_len < MIN_KEY_LEN {
        return Err(CodecError::TooShort);
    }
    let key = Zeroizing::new(r.take(key_len)?.to_vec());
    let peer = r.field()?;
    let name = r.field()?;
    let host: &[u8] = if version == VERSION_V2 { r.field()? } else { &[] };
    if r.offset != data.len() {
        return Err(CodecError::Corrupted);
    }
    let peer_id = std::str::from_utf8(peer).map_err(|_| CodecError::Corrupted)?;
    let name = std::str::from_utf8(name).map_err(|_| CodecError::Corrupted)?;
    let host = std::str::from_utf8(host).map_err(|_| CodecError::Corrupted)?;
    if peer_id.is_empty() {
        return Err(CodecError::Corrupted);
    }
    Ok(Decoded {
        session_key: key,
        peer_id: peer_id.to_owned(),
        device_name: (!name.is_empty()).then(|| name.to_owned()),
        legacy_lan_host: crate::settings::normalize_host(Some(host)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Vec<u8> {
        (0u8..32).collect()
    }

    /// Builds a payload by hand, the way an older build wrote it.
    fn legacy(version: u8, key: &[u8], peer: &str, name: &str, host: Option<&str>) -> Vec<u8> {
        let mut v = MAGIC.to_le_bytes().to_vec();
        v.push(version);
        for f in [key, peer.as_bytes(), name.as_bytes()] {
            v.extend_from_slice(&(f.len() as u16).to_le_bytes());
            v.extend_from_slice(f);
        }
        if let Some(h) = host {
            v.extend_from_slice(&(h.len() as u16).to_le_bytes());
            v.extend_from_slice(h.as_bytes());
        }
        v
    }

    #[test]
    fn round_trip_v2() {
        let enc = encode(&key(), "peer-123", Some("vivo V2437")).unwrap();
        assert_eq!(&enc[..4], b"TDNC"); // "CNDT" little-endian
        assert_eq!(enc[4], VERSION_V2);
        let d = decode(&enc).unwrap();
        assert_eq!(&*d.session_key, &key()[..]);
        assert_eq!(d.peer_id, "peer-123");
        assert_eq!(d.device_name.as_deref(), Some("vivo V2437"));
        assert_eq!(d.legacy_lan_host, None);
    }

    #[test]
    fn encode_matches_swift_layout() {
        let enc = encode(&[7u8; 16], "p", None).unwrap();
        let expected = legacy(2, &[7u8; 16], "p", "", Some(""));
        assert_eq!(&*enc, &expected[..]);
    }

    #[test]
    fn decodes_v1_and_v2_legacy_host() {
        let v1 = legacy(1, &key(), "peer", "", None);
        let d = decode(&v1).unwrap();
        assert_eq!(d.device_name, None);
        assert_eq!(d.legacy_lan_host, None);

        let v2 = legacy(2, &key(), "peer", "Phone", Some(" 192.168.43.1 "));
        let d = decode(&v2).unwrap();
        assert_eq!(d.legacy_lan_host.as_deref(), Some("192.168.43.1"));
        assert_eq!(d.device_name.as_deref(), Some("Phone"));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(encode(&[1u8; 15], "p", None).unwrap_err(), CodecError::TooShort);
        assert_eq!(encode(&key(), "", None).unwrap_err(), CodecError::Corrupted);

        let good = legacy(2, &key(), "peer", "", Some(""));
        let mut bad_magic = good.clone();
        bad_magic[0] ^= 1;
        assert_eq!(decode(&bad_magic).unwrap_err(), CodecError::Corrupted);
        let mut bad_version = good.clone();
        bad_version[4] = 3;
        assert_eq!(decode(&bad_version).unwrap_err(), CodecError::Corrupted);
        let mut trailing = good.clone();
        trailing.push(0);
        assert_eq!(decode(&trailing).unwrap_err(), CodecError::Corrupted);
        assert_eq!(decode(&good[..good.len() - 1]).unwrap_err(), CodecError::Corrupted);
        assert_eq!(decode(&[]).unwrap_err(), CodecError::Corrupted);
        assert_eq!(decode(&legacy(2, &[1u8; 8], "p", "", Some(""))).unwrap_err(), CodecError::TooShort);
        assert_eq!(decode(&legacy(2, &key(), "", "", Some(""))).unwrap_err(), CodecError::Corrupted);
        let mut bad_utf8 = legacy(1, &key(), "pe", "", None);
        let n = bad_utf8.len();
        bad_utf8[n - 3] = 0xFF; // inside the peer id
        assert_eq!(decode(&bad_utf8).unwrap_err(), CodecError::Corrupted);
    }

    #[test]
    fn debug_never_prints_key() {
        let d = decode(&encode(&[0xAB; 16], "peer", None).unwrap()).unwrap();
        let s = format!("{d:?}");
        assert!(!s.contains("171") && !s.contains("ab") && !s.contains("peer\""));
    }
}
