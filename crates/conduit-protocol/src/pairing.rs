//! Out-of-band QR/code pairing protocol over an ephemeral TCP listener.
//!
//! URI format (NEVER contains `session.key`):
//! ```text
//! conduit://pair?v=1&host=<ip>&port=<port>&tok=<32-byte-hex>&fp=<sha256-of-responder-ecdh-pub-hex>&name=<url-encoded-name>
//! ```
//!
//! Wire flow:
//! ```text
//! initiator -> PAIR_HELLO     { version:u8(1) || initiator_pub[65] || initiator_nonce[16] || peer_name:str }
//! responder -> PAIR_CHALLENGE { responder_pub[65] || responder_nonce[16] || peer_name:str }
//! initiator verifies SHA-256(responder_pub) == fp (constant time)
//! both compute shared = ECDH(...), PRK = HKDF-Extract(initiator_nonce || responder_nonce, shared || pairing_token)
//! initiator -> PAIR_CONFIRM   { pair_c2s_mac[32] }
//! responder verifies pair_c2s_mac (constant time), persists (new_session_key, peer_id)
//! responder -> PAIR_OK        { pair_s2c_mac[32] }  (or PAIR_ERR { code:u8 })
//! ```

use crate::auth::{new_nonce, MAC_LEN, NONCE_LEN};
use crate::ecdh::{
    ct_eq, hex_lower, validate_public_key_bytes, zeroize_bytes, EphemeralKeypair, PUB_KEY_LEN,
};
use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind};
use crate::wire::{put_string, Reader};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use zeroize::{Zeroize, Zeroizing};

/// Returns `true` iff `ip` is safe for direct local/tunnel communication:
/// loopback (`127.0.0.0/8`, `::1`), RFC 1918 private IPv4 (`10/8`, `172.16/12`, `192.168/16`),
/// IPv4 link-local (`169.254/16`), or IPv6 ULA (`fc00::/7`) / link-local (`fe80::/10`).
/// Unspecified, multicast, broadcast, CGNAT, and public/routable addresses return `false`.
pub fn is_allowed_lan_ip(ip: IpAddr) -> bool {
    fn is_allowed_v4(v4: Ipv4Addr) -> bool {
        v4.is_loopback() || v4.is_private() || v4.is_link_local()
    }

    match ip {
        IpAddr::V4(v4) => is_allowed_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_allowed_v4(v4);
            }
            if v6.is_loopback() {
                return true;
            }
            let seg0 = v6.segments()[0];
            // fc00::/7 (ULA) or fe80::/10 (unicast link-local)
            (seg0 & 0xfe00) == 0xfc00 || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

pub const PAIRING_PROTOCOL_VERSION: u8 = 1;
pub const PAIRING_TOKEN_LEN: usize = 32;
pub const FINGERPRINT_LEN: usize = 32;
pub const SESSION_KEY_LEN: usize = 32;
pub const PEER_ID_LEN: usize = 16;
pub const PAIRING_TTL_SECS: u64 = 120;
pub const PAIRING_MAX_FAILED_ATTEMPTS: usize = 3;
pub const PAIRING_READ_TIMEOUT_SECS: u64 = 3;
/// Cap pre-auth pairing frames tightly (max PAIR_HELLO is 1 + 65 + 16 + 2 + 256 = 340 bytes).
pub const PAIRING_MAX_PAYLOAD: usize = 512;
pub const MAX_PEER_NAME_LEN: usize = 256;

const INFO_PAIR_MAC: &[u8] = b"conduit-v3-pair-mac";
const INFO_PAIRED_KEY: &[u8] = b"conduit-v3-paired-key";
const INFO_PEER_ID: &[u8] = b"conduit-v3-peer-id";
const INFO_SAS: &[u8] = b"conduit-v3-sas";
const CTX_PAIR_C2S: &[u8] = b"conduit-v3-pair-c2s";
const CTX_PAIR_S2C: &[u8] = b"conduit-v3-pair-s2c";

type HmacSha256 = Hmac<Sha256>;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairErrorCode {
    BadVersion = 1,
    BadProof = 2,
    Malformed = 3,
    Locked = 4,
}

/// Computes `SHA-256(pub_key)` for pairing URI pinning.
pub fn pubkey_fingerprint(pub_key: &[u8; PUB_KEY_LEN]) -> [u8; FINGERPRINT_LEN] {
    Sha256::digest(pub_key).into()
}

/// Generates a random 32-byte pairing token.
pub fn new_pairing_token() -> Result<[u8; PAIRING_TOKEN_LEN], ProtocolError> {
    let mut tok = [0u8; PAIRING_TOKEN_LEN];
    getrandom::getrandom(&mut tok).map_err(|_| ProtocolError::Random)?;
    Ok(tok)
}

pub fn pair_err_frame(code: PairErrorCode) -> Frame {
    Frame::new(FrameKind::PairErr, 0, vec![code as u8])
}

/// Parsed pairing URI (`conduit://pair?...`). Never logs its secret `token`.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingUri {
    pub version: u8,
    pub host: IpAddr,
    pub port: u16,
    pub token: [u8; PAIRING_TOKEN_LEN],
    pub fingerprint: [u8; FINGERPRINT_LEN],
    pub name: String,
}

impl fmt::Debug for PairingUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingUri")
            .field("version", &self.version)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("token", &"<redacted>")
            .field("fingerprint", &hex_lower(&self.fingerprint))
            .field("name", &self.name)
            .finish()
    }
}

impl Drop for PairingUri {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

impl PairingUri {
    pub fn parse(raw: &str) -> Result<Self, ProtocolError> {
        let trimmed = raw.trim();
        let query = trimmed
            .strip_prefix("conduit://pair?")
            .ok_or(ProtocolError::InvalidPairingUri("expected conduit://pair? scheme"))?;
        if query.is_empty() {
            return Err(ProtocolError::InvalidPairingUri("empty query"));
        }

        let mut seen = HashSet::new();
        let mut version: Option<u8> = None;
        let mut host: Option<IpAddr> = None;
        let mut port: Option<u16> = None;
        let mut token: Option<[u8; PAIRING_TOKEN_LEN]> = None;
        let mut fingerprint: Option<[u8; FINGERPRINT_LEN]> = None;
        let mut name: Option<String> = None;

        for pair in query.split('&') {
            let (k, v) = pair
                .split_once('=')
                .ok_or(ProtocolError::InvalidPairingUri("malformed query parameter"))?;
            if k.is_empty() || !seen.insert(k) {
                return Err(ProtocolError::InvalidPairingUri("duplicate or empty query key"));
            }
            match k {
                "v" => {
                    let parsed = v
                        .parse::<u8>()
                        .map_err(|_| ProtocolError::InvalidPairingUri("invalid version"))?;
                    if parsed != PAIRING_PROTOCOL_VERSION {
                        return Err(ProtocolError::UnsupportedVersion(parsed));
                    }
                    version = Some(parsed);
                }
                "host" => {
                    let decoded = percent_decode(v)?;
                    let clean = decoded.strip_prefix('[').and_then(|s| s.strip_suffix(']')).unwrap_or(&decoded);
                    let ip = clean
                        .parse::<IpAddr>()
                        .map_err(|_| ProtocolError::InvalidPairingUri("host must be an IP literal"))?;
                    if !is_allowed_lan_ip(ip) {
                        return Err(ProtocolError::InvalidPairingUri(
                            "host IP must be loopback, private, or link-local",
                        ));
                    }
                    host = Some(ip);
                }
                "port" => {
                    let p = v
                        .parse::<u16>()
                        .map_err(|_| ProtocolError::InvalidPairingUri("invalid port"))?;
                    if p == 0 {
                        return Err(ProtocolError::InvalidPairingUri("port must be non-zero"));
                    }
                    port = Some(p);
                }
                "tok" => {
                    let bytes = decode_hex_fixed::<PAIRING_TOKEN_LEN>(v)
                        .map_err(|_| ProtocolError::InvalidPairingUri("invalid pairing token hex"))?;
                    token = Some(bytes);
                }
                "fp" => {
                    let bytes = decode_hex_fixed::<FINGERPRINT_LEN>(v)
                        .map_err(|_| ProtocolError::InvalidPairingUri("invalid fingerprint hex"))?;
                    fingerprint = Some(bytes);
                }
                "name" => {
                    let decoded = percent_decode(v)?;
                    validate_peer_name(&decoded)?;
                    name = Some(decoded);
                }
                _ => return Err(ProtocolError::InvalidPairingUri("unknown query parameter")),
            }
        }

        Ok(Self {
            version: version.ok_or(ProtocolError::InvalidPairingUri("missing v"))?,
            host: host.ok_or(ProtocolError::InvalidPairingUri("missing host"))?,
            port: port.ok_or(ProtocolError::InvalidPairingUri("missing port"))?,
            token: token.ok_or(ProtocolError::InvalidPairingUri("missing tok"))?,
            fingerprint: fingerprint.ok_or(ProtocolError::InvalidPairingUri("missing fp"))?,
            name: name.ok_or(ProtocolError::InvalidPairingUri("missing name"))?,
        })
    }

    pub fn encode(&self) -> String {
        let host_str = match self.host {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => percent_encode(&v6.to_string()),
        };
        format!(
            "conduit://pair?v={}&host={}&port={}&tok={}&fp={}&name={}",
            self.version,
            host_str,
            self.port,
            hex_lower(&self.token),
            hex_lower(&self.fingerprint),
            percent_encode(&self.name)
        )
    }
}

/// Result of a completed pairing exchange. Zeroizes `session_key` on drop.
#[derive(Clone, PartialEq, Eq)]
pub struct PairedCredentials {
    pub session_key: [u8; SESSION_KEY_LEN],
    pub peer_id: String,
    pub device_name: String,
    pub sas_code: String,
}

impl fmt::Debug for PairedCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedCredentials")
            .field("session_key", &"<redacted>")
            .field("peer_id", &self.peer_id)
            .field("device_name", &self.device_name)
            .field("sas_code", &self.sas_code)
            .finish()
    }
}

impl Drop for PairedCredentials {
    fn drop(&mut self) {
        self.session_key.zeroize();
    }
}

struct DerivedPairing {
    c2s_mac: [u8; MAC_LEN],
    s2c_mac: [u8; MAC_LEN],
    credentials: PairedCredentials,
}

impl Drop for DerivedPairing {
    fn drop(&mut self) {
        self.c2s_mac.zeroize();
        self.s2c_mac.zeroize();
    }
}

fn derive_pairing(
    shared: &[u8; 32],
    pairing_token: &[u8; PAIRING_TOKEN_LEN],
    initiator_nonce: &[u8; NONCE_LEN],
    responder_nonce: &[u8; NONCE_LEN],
    transcript: &[u8],
    peer_name: String,
) -> Result<DerivedPairing, ProtocolError> {
    let mut salt = [0u8; NONCE_LEN * 2];
    salt[..NONCE_LEN].copy_from_slice(initiator_nonce);
    salt[NONCE_LEN..].copy_from_slice(responder_nonce);

    let mut ikm = [0u8; 32 + PAIRING_TOKEN_LEN];
    ikm[..32].copy_from_slice(shared);
    ikm[32..].copy_from_slice(pairing_token);

    let (mut prk, hkdf) = Hkdf::<Sha256>::extract(Some(&salt), &ikm);
    ikm.zeroize();
    salt.zeroize();

    let mut mac_key = [0u8; 32];
    let mut session_key = [0u8; SESSION_KEY_LEN];
    let mut peer_id_raw = [0u8; PEER_ID_LEN];
    let mut sas_raw = [0u8; 4];

    let expand_res = hkdf
        .expand(INFO_PAIR_MAC, &mut mac_key)
        .and_then(|()| hkdf.expand(INFO_PAIRED_KEY, &mut session_key))
        .and_then(|()| hkdf.expand(INFO_PEER_ID, &mut peer_id_raw))
        .and_then(|()| hkdf.expand(INFO_SAS, &mut sas_raw))
        .map_err(|_| ProtocolError::Malformed("pairing hkdf failed"));
    prk.zeroize();
    if let Err(e) = expand_res {
        mac_key.zeroize();
        session_key.zeroize();
        return Err(e);
    }

    let c2s_mac = pair_mac(&mac_key, CTX_PAIR_C2S, transcript)?;
    let s2c_mac = pair_mac(&mac_key, CTX_PAIR_S2C, transcript)?;
    mac_key.zeroize();

    let sas_num = u32::from_be_bytes(sas_raw) % 1_000_000;
    let sas_code = format!("{sas_num:06}");
    let peer_id = hex_lower(&peer_id_raw);

    Ok(DerivedPairing {
        c2s_mac,
        s2c_mac,
        credentials: PairedCredentials {
            session_key,
            peer_id,
            device_name: peer_name,
            sas_code,
        },
    })
}

fn pair_mac(key: &[u8; 32], ctx: &[u8], transcript: &[u8]) -> Result<[u8; MAC_LEN], ProtocolError> {
    let mut m = HmacSha256::new_from_slice(key)
        .map_err(|_| ProtocolError::Malformed("invalid pairing mac key"))?;
    m.update(ctx);
    m.update(transcript);
    Ok(m.finalize().into_bytes().into())
}

fn validate_peer_name(name: &str) -> Result<(), ProtocolError> {
    if name.is_empty() || name.len() > MAX_PEER_NAME_LEN || name.chars().any(|c| c.is_control()) {
        return Err(ProtocolError::Malformed("invalid peer name"));
    }
    Ok(())
}

fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String, ProtocolError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(ProtocolError::InvalidPairingUri("truncated percent escape"));
            }
            let hi = hex_nibble(bytes[i + 1])
                .ok_or(ProtocolError::InvalidPairingUri("bad percent escape"))?;
            let lo = hex_nibble(bytes[i + 2])
                .ok_or(ProtocolError::InvalidPairingUri("bad percent escape"))?;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| ProtocolError::InvalidPairingUri("invalid utf-8"))
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn decode_hex_fixed<const N: usize>(s: &str) -> Result<[u8; N], ProtocolError> {
    if s.len() != N * 2 {
        return Err(ProtocolError::Malformed("bad hex length"));
    }
    let bytes = s.as_bytes();
    let mut out = [0u8; N];
    for i in 0..N {
        let hi = hex_nibble(bytes[i * 2]).ok_or(ProtocolError::Malformed("bad hex digit"))?;
        let lo = hex_nibble(bytes[i * 2 + 1]).ok_or(ProtocolError::Malformed("bad hex digit"))?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn pair_peer_error_or(frame: &Frame, expected: FrameKind) -> Result<(), ProtocolError> {
    if frame.kind == FrameKind::PairErr {
        let code = frame.payload.first().copied().unwrap_or(0);
        if code == PairErrorCode::BadVersion as u8 {
            return Err(ProtocolError::ProtocolMismatch);
        }
        return Err(ProtocolError::PeerRejected(code));
    }
    if frame.kind != expected {
        return Err(ProtocolError::UnexpectedFrame);
    }
    Ok(())
}

/// Initiator (scanner / Mac) side of the pairing protocol.
pub struct PairingInitiator {
    token: [u8; PAIRING_TOKEN_LEN],
    expected_fp: [u8; FINGERPRINT_LEN],
    initiator_nonce: [u8; NONCE_LEN],
    ephemeral: EphemeralKeypair,
    hello_payload: Vec<u8>,
    expected_s2c_mac: Option<[u8; MAC_LEN]>,
    pending_creds: Option<PairedCredentials>,
}

impl PairingInitiator {
    /// Starts an out-of-band pairing exchange from a parsed [`PairingUri`].
    pub fn start(
        uri: &PairingUri,
        host_name: &str,
        nonce: [u8; NONCE_LEN],
    ) -> Result<(Self, Frame), ProtocolError> {
        let ephemeral = EphemeralKeypair::generate()?;
        Self::start_with_keypair(uri, host_name, nonce, ephemeral)
    }

    pub(crate) fn start_with_keypair(
        uri: &PairingUri,
        host_name: &str,
        nonce: [u8; NONCE_LEN],
        ephemeral: EphemeralKeypair,
    ) -> Result<(Self, Frame), ProtocolError> {
        validate_peer_name(host_name)?;
        let mut payload = Vec::with_capacity(1 + PUB_KEY_LEN + NONCE_LEN + 2 + host_name.len());
        payload.push(PAIRING_PROTOCOL_VERSION);
        payload.extend_from_slice(ephemeral.public_key_bytes());
        payload.extend_from_slice(&nonce);
        put_string(&mut payload, host_name, MAX_PEER_NAME_LEN)?;
        let frame = Frame::new(FrameKind::PairHello, 0, payload.clone());
        Ok((
            Self {
                token: uri.token,
                expected_fp: uri.fingerprint,
                initiator_nonce: nonce,
                ephemeral,
                hello_payload: payload,
                expected_s2c_mac: None,
                pending_creds: None,
            },
            frame,
        ))
    }

    /// Validates `PAIR_CHALLENGE`, pins `SHA-256(responder_pub) == fp`, derives keys, and emits `PAIR_CONFIRM`.
    pub fn on_challenge(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        pair_peer_error_or(frame, FrameKind::PairChallenge)?;
        let mut r = Reader::new(&frame.payload);
        let raw_responder_pub = r.array::<PUB_KEY_LEN>()?;
        let responder_nonce = r.array::<NONCE_LEN>()?;
        let responder_name = r.string(MAX_PEER_NAME_LEN)?;
        r.finish()?;
        validate_peer_name(&responder_name)?;

        let responder_pub = validate_public_key_bytes(&raw_responder_pub)?;
        let actual_fp = pubkey_fingerprint(&responder_pub);
        if !ct_eq(&actual_fp, &self.expected_fp) {
            return Err(ProtocolError::FingerprintMismatch);
        }

        let shared = Zeroizing::new(self.ephemeral.diffie_hellman(&responder_pub)?);
        let mut transcript = Vec::with_capacity(self.hello_payload.len() + frame.payload.len());
        transcript.extend_from_slice(&self.hello_payload);
        transcript.extend_from_slice(&frame.payload);

        let derived = derive_pairing(
            &shared,
            &self.token,
            &self.initiator_nonce,
            &responder_nonce,
            &transcript,
            responder_name,
        )?;
        self.expected_s2c_mac = Some(derived.s2c_mac);
        let confirm = Frame::new(FrameKind::PairConfirm, 0, derived.c2s_mac.to_vec());
        self.pending_creds = Some(derived.credentials.clone());
        Ok(confirm)
    }

    /// Verifies `PAIR_OK` in constant time and returns the paired credentials.
    pub fn on_ok(mut self, frame: &Frame) -> Result<PairedCredentials, ProtocolError> {
        pair_peer_error_or(frame, FrameKind::PairOk)?;
        let expected_s2c = self.expected_s2c_mac.ok_or(ProtocolError::UnexpectedFrame)?;
        if frame.payload.len() != MAC_LEN || !ct_eq(&frame.payload, &expected_s2c) {
            return Err(ProtocolError::AuthFailed);
        }
        self.pending_creds.take().ok_or(ProtocolError::UnexpectedFrame)
    }
}

impl Drop for PairingInitiator {
    fn drop(&mut self) {
        self.token.zeroize();
        zeroize_bytes(&mut self.initiator_nonce);
        if let Some(m) = &mut self.expected_s2c_mac {
            m.zeroize();
        }
        self.pending_creds = None;
    }
}

/// Listener-lifetime responder state generating the pairing URI and ephemeral ECDH key.
pub struct PairingResponder {
    uri: PairingUri,
    ephemeral: EphemeralKeypair,
}

impl PairingResponder {
    pub fn new(host: IpAddr, port: u16, name: &str, token: [u8; PAIRING_TOKEN_LEN]) -> Result<Self, ProtocolError> {
        let ephemeral = EphemeralKeypair::generate()?;
        Self::new_with_keypair(host, port, name, token, ephemeral)
    }

    pub(crate) fn new_with_keypair(
        host: IpAddr,
        port: u16,
        name: &str,
        token: [u8; PAIRING_TOKEN_LEN],
        ephemeral: EphemeralKeypair,
    ) -> Result<Self, ProtocolError> {
        if !is_allowed_lan_ip(host) {
            return Err(ProtocolError::InvalidPairingUri(
                "host IP must be loopback, private, or link-local",
            ));
        }
        if port == 0 {
            return Err(ProtocolError::InvalidPairingUri("port must be non-zero"));
        }
        validate_peer_name(name)?;
        let fingerprint = pubkey_fingerprint(ephemeral.public_key_bytes());
        Ok(Self {
            uri: PairingUri {
                version: PAIRING_PROTOCOL_VERSION,
                host,
                port,
                token,
                fingerprint,
                name: name.to_owned(),
            },
            ephemeral,
        })
    }

    pub fn uri(&self) -> &PairingUri {
        &self.uri
    }

    pub fn uri_string(&self) -> String {
        self.uri.encode()
    }

    /// Creates a fresh per-connection attempt with `responder_nonce`.
    pub fn accept(&self, responder_nonce: [u8; NONCE_LEN]) -> PairingResponderAttempt<'_> {
        PairingResponderAttempt {
            responder: self,
            responder_nonce,
            expected_c2s_mac: None,
            s2c_mac: None,
            pending_creds: None,
        }
    }

    /// Convenience helper creating a fresh random nonce for one accepted connection.
    pub fn accept_random(&self) -> Result<PairingResponderAttempt<'_>, ProtocolError> {
        Ok(self.accept(new_nonce()?))
    }

    pub fn reject_frame(err: &ProtocolError) -> Frame {
        pair_err_frame(match err {
            ProtocolError::UnsupportedVersion(_) => PairErrorCode::BadVersion,
            ProtocolError::AuthFailed | ProtocolError::FingerprintMismatch => PairErrorCode::BadProof,
            _ => PairErrorCode::Malformed,
        })
    }
}

/// One incoming pairing attempt handled by a [`PairingResponder`].
pub struct PairingResponderAttempt<'a> {
    responder: &'a PairingResponder,
    responder_nonce: [u8; NONCE_LEN],
    expected_c2s_mac: Option<[u8; MAC_LEN]>,
    s2c_mac: Option<[u8; MAC_LEN]>,
    pending_creds: Option<PairedCredentials>,
}

impl<'a> PairingResponderAttempt<'a> {
    pub fn on_hello(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        if frame.kind != FrameKind::PairHello || frame.flags != 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&frame.payload);
        let version = r.u8()?;
        if version != PAIRING_PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let raw_initiator_pub = r.array::<PUB_KEY_LEN>()?;
        let initiator_nonce = r.array::<NONCE_LEN>()?;
        let initiator_name = r.string(MAX_PEER_NAME_LEN)?;
        r.finish()?;
        validate_peer_name(&initiator_name)?;
        let initiator_pub = validate_public_key_bytes(&raw_initiator_pub)?;

        let mut challenge_payload =
            Vec::with_capacity(PUB_KEY_LEN + NONCE_LEN + 2 + self.responder.uri.name.len());
        challenge_payload.extend_from_slice(self.responder.ephemeral.public_key_bytes());
        challenge_payload.extend_from_slice(&self.responder_nonce);
        put_string(&mut challenge_payload, &self.responder.uri.name, MAX_PEER_NAME_LEN)?;

        let shared = Zeroizing::new(self.responder.ephemeral.diffie_hellman(&initiator_pub)?);
        let mut transcript = Vec::with_capacity(frame.payload.len() + challenge_payload.len());
        transcript.extend_from_slice(&frame.payload);
        transcript.extend_from_slice(&challenge_payload);

        let derived = derive_pairing(
            &shared,
            &self.responder.uri.token,
            &initiator_nonce,
            &self.responder_nonce,
            &transcript,
            initiator_name,
        )?;
        self.expected_c2s_mac = Some(derived.c2s_mac);
        self.s2c_mac = Some(derived.s2c_mac);
        self.pending_creds = Some(derived.credentials.clone());
        Ok(Frame::new(FrameKind::PairChallenge, 0, challenge_payload))
    }

    /// Verifies `PAIR_CONFIRM` in constant time and returns `(PAIR_OK, PairedCredentials)`.
    pub fn on_confirm(mut self, frame: &Frame) -> Result<(Frame, PairedCredentials), ProtocolError> {
        if frame.kind != FrameKind::PairConfirm || frame.flags != 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let expected_c2s = self.expected_c2s_mac.ok_or(ProtocolError::UnexpectedFrame)?;
        let s2c = self.s2c_mac.ok_or(ProtocolError::UnexpectedFrame)?;
        if frame.payload.len() != MAC_LEN || !ct_eq(&frame.payload, &expected_c2s) {
            return Err(ProtocolError::AuthFailed);
        }
        let creds = self.pending_creds.take().ok_or(ProtocolError::UnexpectedFrame)?;
        Ok((Frame::new(FrameKind::PairOk, 0, s2c.to_vec()), creds))
    }
}

impl Drop for PairingResponderAttempt<'_> {
    fn drop(&mut self) {
        zeroize_bytes(&mut self.responder_nonce);
        if let Some(m) = &mut self.expected_c2s_mac {
            m.zeroize();
        }
        if let Some(m) = &mut self.s2c_mac {
            m.zeroize();
        }
        self.pending_creds = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    const TOK: [u8; 32] = [0xAB; 32];
    const INONCE: [u8; 16] = [0x12; 16];
    const RNONCE: [u8; 16] = [0x34; 16];

    #[test]
    fn pairing_uri_roundtrip_and_redacted_debug() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9 Pro+", TOK).unwrap();
        let encoded = responder.uri_string();
        assert!(encoded.starts_with("conduit://pair?v=1&host=127.0.0.1&port=54321&tok="));
        assert!(encoded.ends_with("&name=Pixel%209%20Pro%2B"));
        let parsed = PairingUri::parse(&encoded).unwrap();
        assert_eq!(parsed, *responder.uri());

        let dbg = format!("{:?}", parsed);
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains(&hex_lower(&TOK)));

        // IPv6 host roundtrip.
        let r6 = PairingResponder::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 4444, "Mac Studio", TOK).unwrap();
        let parsed6 = PairingUri::parse(&r6.uri_string()).unwrap();
        assert_eq!(parsed6.host, IpAddr::V6(Ipv6Addr::LOCALHOST));
        assert_eq!(parsed6.name, "Mac Studio");
    }

    #[test]
    fn pairing_uri_rejects_malformed_inputs() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 5000, "Phone", TOK).unwrap();
        let valid = responder.uri_string();

        assert!(PairingUri::parse("http://pair?v=1").is_err());
        assert!(PairingUri::parse("conduit://pair?").is_err());
        assert!(PairingUri::parse(&valid.replace("v=1", "v=2")).is_err());
        assert!(PairingUri::parse(&valid.replace("host=127.0.0.1", "host=evil.example")).is_err());
        assert!(PairingUri::parse(&valid.replace("host=127.0.0.1", "host=0.0.0.0")).is_err());
        assert!(PairingUri::parse(&valid.replace("port=5000", "port=0")).is_err());
        assert!(PairingUri::parse(&valid.replace("tok=", "tok=zz")).is_err());
        assert!(PairingUri::parse(&valid.replace("name=Phone", "name=")).is_err());
        assert!(PairingUri::parse(&format!("{valid}&extra=1")).is_err());
        assert!(PairingUri::parse(&format!("{valid}&v=1")).is_err());
    }

    #[test]
    fn valid_pairing_derives_matching_session_key_peer_id_and_sas() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let parsed = PairingUri::parse(&responder.uri_string()).unwrap();

        let (mut init, hello) = PairingInitiator::start(&parsed, "MacBook Pro", INONCE).unwrap();
        let mut attempt = responder.accept(RNONCE);
        let challenge = attempt.on_hello(&hello).unwrap();
        let confirm = init.on_challenge(&challenge).unwrap();
        let (ok, resp_creds) = attempt.on_confirm(&confirm).unwrap();
        let init_creds = init.on_ok(&ok).unwrap();

        assert_eq!(init_creds.session_key, resp_creds.session_key);
        assert_eq!(init_creds.peer_id, resp_creds.peer_id);
        assert_eq!(init_creds.peer_id.len(), 32);
        assert_eq!(init_creds.sas_code, resp_creds.sas_code);
        assert_eq!(init_creds.sas_code.len(), 6);
        assert!(init_creds.sas_code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(init_creds.device_name, "Pixel 9");
        assert_eq!(resp_creds.device_name, "MacBook Pro");
        assert_ne!(init_creds.session_key, TOK);

        let dbg = format!("{:?}", init_creds);
        assert!(dbg.contains("<redacted>"));
        assert!(!dbg.contains(&hex_lower(&init_creds.session_key)));
    }

    #[test]
    fn tampered_responder_pub_is_rejected_by_fingerprint_pinning() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let parsed = PairingUri::parse(&responder.uri_string()).unwrap();
        let (mut init, hello) = PairingInitiator::start(&parsed, "Mac", INONCE).unwrap();

        // Attacker substitutes their own P-256 public key in PAIR_CHALLENGE.
        let attacker = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let mut att_attempt = attacker.accept(RNONCE);
        let fake_challenge = att_attempt.on_hello(&hello).unwrap();
        let err = init.on_challenge(&fake_challenge).unwrap_err();
        assert_eq!(err, ProtocolError::FingerprintMismatch);
    }

    #[test]
    fn wrong_pairing_token_is_rejected() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let mut wrong_uri = PairingUri::parse(&responder.uri_string()).unwrap();
        wrong_uri.token[0] ^= 0xff;

        let (mut init, hello) = PairingInitiator::start(&wrong_uri, "Mac", INONCE).unwrap();
        let mut attempt = responder.accept(RNONCE);
        let challenge = attempt.on_hello(&hello).unwrap();
        let confirm = init.on_challenge(&challenge).unwrap();
        assert_eq!(attempt.on_confirm(&confirm).unwrap_err(), ProtocolError::AuthFailed);
    }

    #[test]
    fn mitm_initiator_key_substitution_is_rejected() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let parsed = PairingUri::parse(&responder.uri_string()).unwrap();
        let (mut init, mut hello) = PairingInitiator::start(&parsed, "Mac", INONCE).unwrap();

        // MITM replaces initiator_pub in PAIR_HELLO before forwarding to responder.
        let mitm_kp = EphemeralKeypair::generate().unwrap();
        hello.payload[1..1 + PUB_KEY_LEN].copy_from_slice(mitm_kp.public_key_bytes());

        let mut attempt = responder.accept(RNONCE);
        let challenge = attempt.on_hello(&hello).unwrap();
        // Initiator accepts challenge because responder_pub still matches fp, then sends confirm
        // computed over its real key + transcript.
        let confirm = init.on_challenge(&challenge).unwrap();
        // Responder rejects because ECDH shared secret and transcript differ.
        assert_eq!(attempt.on_confirm(&confirm).unwrap_err(), ProtocolError::AuthFailed);
    }

    #[test]
    fn failed_attempt_does_not_prevent_valid_retry_under_limit() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let valid_uri = PairingUri::parse(&responder.uri_string()).unwrap();
        let mut wrong_uri = valid_uri.clone();
        wrong_uri.token[0] ^= 0x01;

        let (mut bad_init, bad_hello) = PairingInitiator::start(&wrong_uri, "Bad", INONCE).unwrap();
        let mut a1 = responder.accept(RNONCE);
        let ch1 = a1.on_hello(&bad_hello).unwrap();
        let cf1 = bad_init.on_challenge(&ch1).unwrap();
        assert_eq!(a1.on_confirm(&cf1).unwrap_err(), ProtocolError::AuthFailed);

        let (mut good_init, good_hello) = PairingInitiator::start(&valid_uri, "Mac", INONCE).unwrap();
        let mut a2 = responder.accept([0x55; 16]);
        let ch2 = a2.on_hello(&good_hello).unwrap();
        let cf2 = good_init.on_challenge(&ch2).unwrap();
        let (ok, resp_creds) = a2.on_confirm(&cf2).unwrap();
        let init_creds = good_init.on_ok(&ok).unwrap();
        assert_eq!(init_creds.session_key, resp_creds.session_key);
    }

    /// R-16: pairing frames stay strict; a tail on either side is malformed.
    #[test]
    fn pairing_frames_reject_a_tail() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let parsed = PairingUri::parse(&responder.uri_string()).unwrap();
        let (mut init, mut hello) = PairingInitiator::start(&parsed, "MacBook Pro", INONCE).unwrap();
        hello.payload.push(0xAA);
        let mut attempt = responder.accept(RNONCE);
        assert_eq!(attempt.on_hello(&hello).unwrap_err(), ProtocolError::Malformed("trailing bytes"));
        hello.payload.pop();
        let mut attempt = responder.accept(RNONCE);
        let mut challenge = attempt.on_hello(&hello).unwrap();
        challenge.payload.push(0xAA);
        assert_eq!(init.on_challenge(&challenge).unwrap_err(), ProtocolError::Malformed("trailing bytes"));
    }

    #[test]
    fn pairing_rejects_bad_version() {
        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 54321, "Pixel 9", TOK).unwrap();
        let mut attempt = responder.accept(RNONCE);
        let bad_hello = Frame::new(FrameKind::PairHello, 0, vec![99]);
        let err = attempt.on_hello(&bad_hello).unwrap_err();
        assert_eq!(err, ProtocolError::UnsupportedVersion(99));
        assert_eq!(PairingResponder::reject_frame(&err).payload, vec![1]);
    }

    #[test]
    fn allowed_lan_ip_validation_rejects_public_and_bad_ranges() {
        for ok in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.43.1",
            "169.254.1.2",
            "::1",
            "fc00::1",
            "fd12:3456:789a::1",
            "fe80::1",
            "::ffff:192.168.1.5",
        ] {
            let ip: IpAddr = ok.parse().unwrap();
            assert!(is_allowed_lan_ip(ip), "expected allowed: {ok}");
        }

        for bad in [
            "0.0.0.0",
            "255.255.255.255",
            "8.8.8.8",
            "172.15.255.255",
            "172.32.0.1",
            "100.64.0.1",
            "224.0.0.1",
            "::",
            "2001:4860:4860::8888",
            "ff02::1",
            "::ffff:8.8.8.8",
        ] {
            let ip: IpAddr = bad.parse().unwrap();
            assert!(!is_allowed_lan_ip(ip), "expected rejected: {bad}");
            assert!(PairingResponder::new(ip, 5000, "Bad", TOK).is_err());
        }

        let responder = PairingResponder::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 5000, "Phone", TOK).unwrap();
        let valid = responder.uri_string();
        assert!(PairingUri::parse(&valid.replace("host=127.0.0.1", "host=8.8.8.8")).is_err());
    }
}
