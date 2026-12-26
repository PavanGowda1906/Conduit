//! Nearby link over Bluetooth LE (anywhere-link plan, Phase 1): how a paired Mac finds the
//! phone's current addresses when no network discovery reaches it (a phone behind routers,
//! QR pairing behind a NAT). Bluetooth only carries this bootstrap, never content.
//!
//! ```text
//! advert     service data under BLE_SERVICE_UUID: version u8 | token[8]
//!            token = HMAC-SHA256(advert_key, "conduit-ble-token" || slot u64)[..8],
//!            slot = unix seconds / 900: it rotates every 15 minutes, so a listener can tell
//!            "a Conduit phone" but cannot follow one phone across slots or link it to a Mac.
//! challenge  Mac -> phone (GATT write): version u8 | mac_nonce[16]
//! answer     phone -> Mac (GATT read):  version u8 | phone_nonce[12] | ChaCha20-Poly1305 ciphertext
//!            key   = seal_key, nonce = phone_nonce,
//!            aad   = "conduit-ble-v1/candidates" || mac_nonce   (an old answer cannot be replayed)
//!            plain = count u8 | count x (family u8 (4|6) | address (4|16) | port u16)
//! keys       HKDF-SHA256(ikm = paired session secret, salt = "conduit-ble-v1"):
//!            advert_key = expand("advert", 32), seal_key = expand("seal", 32)
//! ```
//!
//! Anyone nearby can send a challenge and read an answer; without the pairing secret it is
//! ciphertext. The keys are zeroized on drop. Integers are little-endian.

use crate::error::ProtocolError;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

pub const BLE_VERSION: u8 = 1;
/// Conduit's GATT service (a random 128-bit UUID: it says "a Conduit device", never which one).
pub const BLE_SERVICE_UUID: &str = "8f3c2a71-5d4e-4b9a-9e61-2c7d0b5a43f1";
/// The one characteristic: write a challenge, then read the sealed answer.
pub const BLE_CANDIDATES_CHAR_UUID: &str = "8f3c2a72-5d4e-4b9a-9e61-2c7d0b5a43f1";
pub const BLE_TOKEN_LEN: usize = 8;
pub const BLE_SLOT_SECONDS: u64 = 900;
pub const BLE_MAC_NONCE_LEN: usize = 16;
pub const BLE_PHONE_NONCE_LEN: usize = 12;
pub const MAX_BLE_CANDIDATES: usize = 6;
/// Longest answer: version + nonce + 6 IPv6 candidates + count + tag.
pub const MAX_BLE_ANSWER_LEN: usize = 1 + BLE_PHONE_NONCE_LEN + 1 + MAX_BLE_CANDIDATES * 19 + 16;

const SALT: &[u8] = b"conduit-ble-v1";
const TOKEN_LABEL: &[u8] = b"conduit-ble-token";
const MDNS_LABEL: &[u8] = b"conduit-mdns-tag";
const PAIR_SALT: &[u8] = b"conduit-ble-pair-v1";
const KNOCK_SALT: &[u8] = b"conduit-pair-knock-v1";
const KNOCK_LABEL: &[u8] = b"conduit-pair-knock";
/// The phone's knock nonce on a reverse-dial pairing connection.
pub const PAIR_KNOCK_NONCE_LEN: usize = 16;
pub const PAIR_KNOCK_MAC_LEN: usize = 32;

/// Reverse-dial QR pairing (plan 1.3): the key that proves "I saw this QR" before the phone says
/// anything on a connection the Mac dialed. HKDF-SHA256(ikm = QR token, salt "conduit-pair-knock-v1",
/// info "knock"). Zeroized on drop.
pub struct PairKnockKey([u8; 32]);

impl Drop for PairKnockKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl PairKnockKey {
    pub fn derive(qr_token: &[u8]) -> Result<Self, ProtocolError> {
        if qr_token.len() != 32 {
            return Err(ProtocolError::Malformed("pair knock: token must be 32 bytes"));
        }
        let mut k = [0u8; 32];
        Hkdf::<Sha256>::new(Some(KNOCK_SALT), qr_token)
            .expand(b"knock", &mut k)
            .map_err(|_| ProtocolError::Malformed("pair knock: hkdf"))?;
        Ok(Self(k))
    }

    /// The dialer's answer to the phone's `nonce`.
    pub fn answer(&self, nonce: &[u8; PAIR_KNOCK_NONCE_LEN]) -> [u8; PAIR_KNOCK_MAC_LEN] {
        let mut out = [0u8; PAIR_KNOCK_MAC_LEN];
        if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(&self.0) {
            mac.update(KNOCK_LABEL);
            mac.update(nonce);
            out.copy_from_slice(&mac.finalize().into_bytes());
        }
        out
    }

    /// Constant-time check of a dialer's answer.
    pub fn verify(&self, nonce: &[u8; PAIR_KNOCK_NONCE_LEN], answer: &[u8]) -> bool {
        answer.len() == PAIR_KNOCK_MAC_LEN && bool::from(self.answer(nonce).ct_eq(answer))
    }
}
/// Slots back the Mac still accepts (24 h). The phone rotates on a timer that stops while its CPU
/// sleeps, so after a long idle it can advertise an old slot until it wakes; unlinkability comes
/// from the phone rotating, not from the Mac refusing old values.
pub const BLE_ACCEPT_PAST_SLOTS: u64 = 96;

fn accepted_slots(unix_seconds: u64) -> std::ops::RangeInclusive<u64> {
    let slot = ble_slot(unix_seconds);
    slot.saturating_sub(BLE_ACCEPT_PAST_SLOTS)..=slot.saturating_add(1)
}
const AAD_LABEL: &[u8] = b"conduit-ble-v1/candidates";
const TAG_LEN: usize = 16;

type HmacSha256 = Hmac<Sha256>;

/// The 15-minute slot `unix_seconds` falls in.
pub fn ble_slot(unix_seconds: u64) -> u64 {
    unix_seconds / BLE_SLOT_SECONDS
}

/// One address the phone listens on (Conduit's TCP port, usually 27777).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BleCandidate {
    pub ip: IpAddr,
    pub port: u16,
}

impl BleCandidate {
    /// Only addresses a Mac can dial: no unspecified, loopback, multicast, broadcast or
    /// link-local ones (an IPv6 link-local address needs a scope this format cannot carry).
    pub fn is_dialable(&self) -> bool {
        if self.port == 0 {
            return false;
        }
        match self.ip {
            IpAddr::V4(v4) => {
                !(v4.is_unspecified() || v4.is_loopback() || v4.is_multicast() || v4.is_broadcast() || v4.is_link_local())
            }
            IpAddr::V6(v6) => {
                let link_local = (v6.segments()[0] & 0xffc0) == 0xfe80;
                !(v6.is_unspecified() || v6.is_loopback() || v6.is_multicast() || link_local)
            }
        }
    }
}

/// Keys for one pairing. Zeroized on drop.
pub struct BleKeys {
    advert: [u8; 32],
    seal: [u8; 32],
}

impl Drop for BleKeys {
    fn drop(&mut self) {
        self.advert.zeroize();
        self.seal.zeroize();
    }
}

impl BleKeys {
    /// From the paired session secret (32 bytes).
    pub fn derive(session_secret: &[u8]) -> Result<Self, ProtocolError> {
        Self::derive_salted(session_secret, SALT)
    }

    /// For a QR pairing in progress (plan 1.3, reverse dial): from the QR's one-time 32-byte
    /// token, under its own salt, so these keys never coincide with a pairing's own.
    pub fn derive_for_pairing(qr_token: &[u8]) -> Result<Self, ProtocolError> {
        Self::derive_salted(qr_token, PAIR_SALT)
    }

    fn derive_salted(session_secret: &[u8], salt: &[u8]) -> Result<Self, ProtocolError> {
        if session_secret.len() != 32 {
            return Err(ProtocolError::Malformed("ble: session secret must be 32 bytes"));
        }
        let hk = Hkdf::<Sha256>::new(Some(salt), session_secret);
        let mut keys = Self { advert: [0; 32], seal: [0; 32] };
        hk.expand(b"advert", &mut keys.advert).map_err(|_| ProtocolError::Malformed("ble: hkdf"))?;
        hk.expand(b"seal", &mut keys.seal).map_err(|_| ProtocolError::Malformed("ble: hkdf"))?;
        Ok(keys)
    }

    /// The advert token for `slot`.
    pub fn token(&self, slot: u64) -> [u8; BLE_TOKEN_LEN] {
        let mut out = [0u8; BLE_TOKEN_LEN];
        if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(&self.advert) {
            mac.update(TOKEN_LABEL);
            mac.update(&slot.to_le_bytes());
            out.copy_from_slice(&mac.finalize().into_bytes()[..BLE_TOKEN_LEN]);
        }
        out
    }

    /// True when `token` belongs to this pairing in the slot of `unix_seconds`, the next one, or up
    /// to `BLE_ACCEPT_PAST_SLOTS` back (clock skew, and a phone whose rotation timer slept).
    /// Constant-time per comparison.
    pub fn matches(&self, token: &[u8], unix_seconds: u64) -> bool {
        if token.len() != BLE_TOKEN_LEN {
            return false;
        }
        let mut hit = 0u8;
        for s in accepted_slots(unix_seconds) {
            hit |= self.token(s).ct_eq(token).unwrap_u8();
        }
        hit == 1
    }

    /// The rotating Bonjour tag (anywhere-link plan 1.4): `_conduit._tcp` instance
    /// `Conduit-<tag>` and TXT `t=<tag>`, 16 lowercase hex characters, in place of the stable
    /// peer id, so a stranger on the network cannot follow one phone across 15-minute slots.
    pub fn mdns_tag(&self, slot: u64) -> String {
        let mut out = [0u8; BLE_TOKEN_LEN];
        if let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(&self.advert) {
            mac.update(MDNS_LABEL);
            mac.update(&slot.to_le_bytes());
            out.copy_from_slice(&mac.finalize().into_bytes()[..BLE_TOKEN_LEN]);
        }
        out.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// True when `tag` is this pairing's Bonjour tag in the slot of `unix_seconds`, the next one, or up
    /// to `BLE_ACCEPT_PAST_SLOTS` back.
    pub fn matches_mdns_tag(&self, tag: &str, unix_seconds: u64) -> bool {
        if tag.len() != BLE_TOKEN_LEN * 2 {
            return false;
        }
        let mut hit = 0u8;
        for s in accepted_slots(unix_seconds) {
            hit |= self.mdns_tag(s).as_bytes().ct_eq(tag.as_bytes()).unwrap_u8();
        }
        hit == 1
    }

    /// The phone's answer to `mac_nonce`: its dialable candidates, sealed.
    pub fn seal_candidates(
        &self,
        mac_nonce: &[u8; BLE_MAC_NONCE_LEN],
        phone_nonce: &[u8; BLE_PHONE_NONCE_LEN],
        candidates: &[BleCandidate],
    ) -> Result<Vec<u8>, ProtocolError> {
        let usable: Vec<&BleCandidate> = candidates.iter().filter(|c| c.is_dialable()).take(MAX_BLE_CANDIDATES).collect();
        let mut plain = Vec::with_capacity(1 + usable.len() * 19);
        plain.push(u8::try_from(usable.len()).map_err(|_| ProtocolError::Malformed("ble: too many candidates"))?);
        for c in usable {
            match c.ip {
                IpAddr::V4(v4) => {
                    plain.push(4);
                    plain.extend_from_slice(&v4.octets());
                }
                IpAddr::V6(v6) => {
                    plain.push(6);
                    plain.extend_from_slice(&v6.octets());
                }
            }
            plain.extend_from_slice(&c.port.to_le_bytes());
        }
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.seal));
        let aad = aad(mac_nonce);
        let sealed = cipher
            .encrypt(Nonce::from_slice(phone_nonce), Payload { msg: &plain, aad: &aad })
            .map_err(|_| ProtocolError::Malformed("ble: seal failed"))?;
        plain.zeroize();
        let mut out = Vec::with_capacity(1 + BLE_PHONE_NONCE_LEN + sealed.len());
        out.push(BLE_VERSION);
        out.extend_from_slice(phone_nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Opens the phone's answer to our `mac_nonce`. Fails for another pairing, another
    /// challenge, a replayed or tampered answer, or a malformed list.
    pub fn open_candidates(
        &self,
        mac_nonce: &[u8; BLE_MAC_NONCE_LEN],
        answer: &[u8],
    ) -> Result<Vec<BleCandidate>, ProtocolError> {
        if answer.len() < 1 + BLE_PHONE_NONCE_LEN + 1 + TAG_LEN || answer.len() > MAX_BLE_ANSWER_LEN {
            return Err(ProtocolError::Malformed("ble: answer length"));
        }
        if answer[0] != BLE_VERSION {
            return Err(ProtocolError::Malformed("ble: unknown version"));
        }
        let (nonce, sealed) = answer[1..].split_at(BLE_PHONE_NONCE_LEN);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.seal));
        let aad = aad(mac_nonce);
        let mut plain = cipher
            .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad: &aad })
            .map_err(|_| ProtocolError::Malformed("ble: answer does not open"))?;
        let parsed = parse_candidates(&plain);
        plain.zeroize();
        parsed
    }
}

fn aad(mac_nonce: &[u8; BLE_MAC_NONCE_LEN]) -> Vec<u8> {
    let mut a = Vec::with_capacity(AAD_LABEL.len() + BLE_MAC_NONCE_LEN);
    a.extend_from_slice(AAD_LABEL);
    a.extend_from_slice(mac_nonce);
    a
}

fn parse_candidates(plain: &[u8]) -> Result<Vec<BleCandidate>, ProtocolError> {
    let bad = || ProtocolError::Malformed("ble: candidate list");
    let (&count, mut rest) = plain.split_first().ok_or_else(bad)?;
    if usize::from(count) > MAX_BLE_CANDIDATES {
        return Err(bad());
    }
    let mut out = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let (&family, tail) = rest.split_first().ok_or_else(bad)?;
        let len = match family {
            4 => 4,
            6 => 16,
            _ => return Err(bad()),
        };
        if tail.len() < len + 2 {
            return Err(bad());
        }
        let ip = if family == 4 {
            let mut o = [0u8; 4];
            o.copy_from_slice(&tail[..4]);
            IpAddr::V4(Ipv4Addr::from(o))
        } else {
            let mut o = [0u8; 16];
            o.copy_from_slice(&tail[..16]);
            IpAddr::V6(Ipv6Addr::from(o))
        };
        let port = u16::from_le_bytes([tail[len], tail[len + 1]]);
        let c = BleCandidate { ip, port };
        if !c.is_dialable() {
            return Err(bad());
        }
        out.push(c);
        rest = &tail[len + 2..];
    }
    if !rest.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

/// A fresh random challenge nonce for one GATT exchange.
pub fn new_ble_mac_nonce() -> Result<[u8; BLE_MAC_NONCE_LEN], ProtocolError> {
    let mut n = [0u8; BLE_MAC_NONCE_LEN];
    getrandom::getrandom(&mut n).map_err(|_| ProtocolError::Random)?;
    Ok(n)
}

/// The Mac's challenge: version | mac_nonce.
pub fn encode_ble_challenge(mac_nonce: &[u8; BLE_MAC_NONCE_LEN]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + BLE_MAC_NONCE_LEN);
    out.push(BLE_VERSION);
    out.extend_from_slice(mac_nonce);
    out
}

pub fn decode_ble_challenge(buf: &[u8]) -> Result<[u8; BLE_MAC_NONCE_LEN], ProtocolError> {
    if buf.len() != 1 + BLE_MAC_NONCE_LEN || buf[0] != BLE_VERSION {
        return Err(ProtocolError::Malformed("ble: challenge"));
    }
    let mut n = [0u8; BLE_MAC_NONCE_LEN];
    n.copy_from_slice(&buf[1..]);
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(b: u8) -> [u8; 32] {
        [b; 32]
    }

    fn cands() -> Vec<BleCandidate> {
        vec![
            BleCandidate { ip: "10.20.30.40".parse().expect("v4"), port: 27777 },
            BleCandidate { ip: "2001:db8::5".parse().expect("v6"), port: 27777 },
        ]
    }

    #[test]
    fn tokens_rotate_per_slot_and_differ_per_pairing() {
        let k = BleKeys::derive(&secret(1)).expect("keys");
        let other = BleKeys::derive(&secret(2)).expect("keys");
        assert_ne!(k.token(10), k.token(11));
        assert_ne!(k.token(10), other.token(10));
        // Matches its own slot, the next, and older ones (a sleeping phone); never further ahead.
        let now = 10 * BLE_SLOT_SECONDS + 5;
        assert!(k.matches(&k.token(10), now));
        assert!(k.matches(&k.token(9), now));
        assert!(k.matches(&k.token(11), now));
        assert!(!k.matches(&k.token(12), now));
        assert!(!k.matches(&other.token(10), now));
        assert!(!k.matches(&k.token(10)[..7], now));
        let later = 300 * BLE_SLOT_SECONDS;
        assert!(k.matches(&k.token(300 - BLE_ACCEPT_PAST_SLOTS), later));
        assert!(!k.matches(&k.token(300 - BLE_ACCEPT_PAST_SLOTS - 1), later));
    }

    #[test]
    fn candidates_open_only_for_the_same_pairing_and_challenge() {
        let k = BleKeys::derive(&secret(1)).expect("keys");
        let mac_nonce = [7u8; 16];
        let answer = k.seal_candidates(&mac_nonce, &[9u8; 12], &cands()).expect("seal");
        assert!(answer.len() <= MAX_BLE_ANSWER_LEN);
        assert_eq!(k.open_candidates(&mac_nonce, &answer).expect("open"), cands());
        // Another challenge (a replay), another pairing, a flipped bit: nothing opens.
        assert!(k.open_candidates(&[8u8; 16], &answer).is_err());
        assert!(BleKeys::derive(&secret(2)).expect("keys").open_candidates(&mac_nonce, &answer).is_err());
        let mut tampered = answer.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(k.open_candidates(&mac_nonce, &tampered).is_err());
        let mut wrong_version = answer;
        wrong_version[0] = 2;
        assert!(k.open_candidates(&mac_nonce, &wrong_version).is_err());
    }

    #[test]
    fn only_dialable_addresses_are_sent_at_most_six() {
        let k = BleKeys::derive(&secret(1)).expect("keys");
        let mut list: Vec<BleCandidate> = ["127.0.0.1", "0.0.0.0", "224.0.0.1", "169.254.1.1", "fe80::1", "::1"]
            .iter()
            .map(|s| BleCandidate { ip: s.parse().expect("ip"), port: 27777 })
            .collect();
        list.push(BleCandidate { ip: "192.168.0.50".parse().expect("ip"), port: 0 });
        for i in 0..8u8 {
            list.push(BleCandidate { ip: IpAddr::V4(Ipv4Addr::new(10, 0, 0, i + 1)), port: 27777 });
        }
        let opened = k
            .open_candidates(&[1; 16], &k.seal_candidates(&[1; 16], &[2; 12], &list).expect("seal"))
            .expect("open");
        assert_eq!(opened.len(), MAX_BLE_CANDIDATES);
        assert!(opened.iter().all(|c| c.is_dialable()));
        assert_eq!(opened[0].ip, IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)));
    }

    #[test]
    fn challenges_round_trip_and_bad_input_is_refused() {
        let n = [5u8; 16];
        assert_eq!(decode_ble_challenge(&encode_ble_challenge(&n)).expect("dec"), n);
        assert!(decode_ble_challenge(&[2; 17]).is_err());
        assert!(decode_ble_challenge(&[1; 16]).is_err());
        assert!(BleKeys::derive(&[0; 31]).is_err());
        let k = BleKeys::derive(&secret(1)).expect("keys");
        assert!(k.open_candidates(&n, &[1; 10]).is_err());
        assert!(k.open_candidates(&n, &[1; MAX_BLE_ANSWER_LEN + 1]).is_err());
    }

    #[test]
    fn parse_rejects_malformed_lists() {
        assert!(parse_candidates(&[]).is_err());
        assert!(parse_candidates(&[7]).is_err(), "count above six");
        assert!(parse_candidates(&[1, 5, 0, 0, 0, 0, 0, 0]).is_err(), "unknown family");
        assert!(parse_candidates(&[1, 4, 10, 0, 0, 1]).is_err(), "truncated");
        assert!(parse_candidates(&[1, 4, 10, 0, 0, 1, 0x81, 0x6c, 0]).is_err(), "trailing byte");
        assert!(parse_candidates(&[1, 4, 127, 0, 0, 1, 0x81, 0x6c]).is_err(), "loopback");
        assert_eq!(
            parse_candidates(&[1, 4, 10, 0, 0, 1, 0x81, 0x6c]).expect("ok"),
            vec![BleCandidate { ip: "10.0.0.1".parse().expect("ip"), port: 27777 }]
        );
    }

    /// Pinned bytes for the Kotlin side (secret 01..20, slot 1966000, one IPv4 candidate). The
    /// token was checked against an independent HKDF/HMAC implementation.
    #[test]
    fn golden_vector() {
        let secret: Vec<u8> = (1..=32).collect();
        let k = BleKeys::derive(&secret).expect("keys");
        assert_eq!(crate::hex_lower(&k.token(1_966_000)), "698631e2791aa653");
        let one = [BleCandidate { ip: "10.20.30.40".parse().expect("ip"), port: 27777 }];
        let answer = k.seal_candidates(&[0x11; 16], &[0x22; 12], &one).expect("seal");
        assert_eq!(
            crate::hex_lower(&answer),
            "0122222222222222222222222276e56f7cfbe522e4b8af4becff697237c55b6d5064e70bfd"
        );
        assert_eq!(k.open_candidates(&[0x11; 16], &answer).expect("open"), one);
    }

    #[test]
    fn mdns_tag_rotates_and_matches_recent_slots_only() {
        let keys = BleKeys::derive(&[7u8; 32]).expect("keys");
        let t1 = keys.mdns_tag(1);
        assert_eq!(t1.len(), 16);
        assert_ne!(t1, keys.mdns_tag(2));
        // Golden value shared with Kotlin `BleWireTest`.
        assert_eq!(t1, MDNS_GOLDEN_SLOT1);
        let now = 10 * BLE_SLOT_SECONDS + 5;
        assert!(keys.matches_mdns_tag(&keys.mdns_tag(10), now));
        assert!(keys.matches_mdns_tag(&keys.mdns_tag(9), now));
        assert!(keys.matches_mdns_tag(&keys.mdns_tag(11), now));
        assert!(!keys.matches_mdns_tag(&keys.mdns_tag(12), now));
        // A phone whose rotation timer slept: up to 24 h old still matches, older does not.
        let later = 200 * BLE_SLOT_SECONDS;
        assert!(keys.matches_mdns_tag(&keys.mdns_tag(200 - BLE_ACCEPT_PAST_SLOTS), later));
        assert!(!keys.matches_mdns_tag(&keys.mdns_tag(200 - BLE_ACCEPT_PAST_SLOTS - 1), later));
        assert!(!keys.matches_mdns_tag("zz", now));
        let other = BleKeys::derive(&[8u8; 32]).expect("other");
        assert!(!other.matches_mdns_tag(&keys.mdns_tag(10), now));
    }

    const MDNS_GOLDEN_SLOT1: &str = "d0ea422825bae7f7";

    #[test]
    fn pairing_keys_are_separate_from_paired_keys_and_knock_verifies() {
        let token = [7u8; 32];
        let paired = BleKeys::derive(&token).expect("paired");
        let pairing = BleKeys::derive_for_pairing(&token).expect("pairing");
        assert_ne!(paired.token(1), pairing.token(1), "salts keep them apart");
        // Golden values shared with Kotlin `BleWireTest` (and an independent HKDF/HMAC).
        assert_eq!(hexs(&pairing.token(1)), PAIR_TOKEN_GOLDEN_SLOT1);
        let knock = PairKnockKey::derive(&token).expect("knock");
        let nonce = [3u8; PAIR_KNOCK_NONCE_LEN];
        let ans = knock.answer(&nonce);
        assert_eq!(hexs(&ans), KNOCK_GOLDEN);
        assert!(knock.verify(&nonce, &ans));
        assert!(!knock.verify(&[4u8; PAIR_KNOCK_NONCE_LEN], &ans));
        assert!(!knock.verify(&nonce, &ans[..31]));
        assert!(!PairKnockKey::derive(&[8u8; 32]).expect("other").verify(&nonce, &ans));
        assert!(PairKnockKey::derive(&[1u8; 16]).is_err());
    }

    fn hexs(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    const PAIR_TOKEN_GOLDEN_SLOT1: &str = "61ad728145a300ff";
    const KNOCK_GOLDEN: &str = "e0a93a1e99c3073616585dff38dafe8a6d602bd910ed5572fbf2acbc3e7c935a";
}
