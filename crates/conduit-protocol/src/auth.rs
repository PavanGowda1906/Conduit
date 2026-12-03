//! Mutual challenge-response session auth with ephemeral P-256 ECDH Perfect Forward Secrecy (v3).
//!
//! ```text
//! client -> AUTH_HELLO       { version:u8(3) || client_nonce[16] || client_pub[65] || role:u8? }
//! server -> AUTH_CHALLENGE   { server_nonce[16] || server_pub[65] }
//! client -> AUTH_HELLO|PROOF { HMAC(secret, "conduit-v3-c2s" || cn || sn || client_pub || server_pub || role?) }
//! server -> AUTH_OK          { HMAC(secret, "conduit-v3-s2c" || cn || sn || client_pub || server_pub || role?) }
//!                            (or AUTH_ERR { code:u8 })
//! ```
//!
//! Public keys are 65-byte uncompressed SEC1 points (`0x04 || X[32] || Y[32]`).
//! The session secret never crosses the wire; both sides prove possession of it bound to the
//! full handshake transcript and derive forward-secret AEAD directional keys from
//! `IKM = session_key || ecdh_shared_secret`.
//!
//! The trailing role byte is optional and selects what the session is for ([`SessionRole`]).
//! When it is absent the transcript is byte-identical to the original v3 handshake, so a peer
//! that predates roles interoperates unchanged. When it is present it is folded into both
//! proofs, so a role cannot be stripped, added or flipped in flight without failing auth.

use crate::aead::{derive_session_keys, Role, SessionCipher};
use crate::ecdh::{validate_public_key_bytes, zeroize_bytes, EphemeralKeypair, PUB_KEY_LEN};
use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind};
use crate::wire::Reader;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

/// Protocol v3: ephemeral P-256 ECDH PFS + transcript-bound mutual HMAC + HKDF-SHA256 AEAD.
pub const PROTOCOL_VERSION: u8 = 3;
pub const NONCE_LEN: usize = 16;
pub const MAC_LEN: usize = 32;
/// Flag on the second `AUTH_HELLO` marking it as the proof message.
pub const FLAG_PROOF: u8 = 0x01;
pub const MIN_SECRET_LEN: usize = 16;

const CTX_C2S: &[u8] = b"conduit-v3-c2s";
const CTX_S2C: &[u8] = b"conduit-v3-s2c";

type HmacSha256 = Hmac<Sha256>;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthErrorCode {
    BadVersion = 1,
    BadProof = 2,
    Malformed = 3,
    /// The phone's user disconnected this Mac (or turned Conduit off); retry later, don't re-pair.
    Paused = 4,
}

pub fn new_nonce() -> Result<[u8; NONCE_LEN], ProtocolError> {
    let mut n = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut n).map_err(|_| ProtocolError::Random)?;
    Ok(n)
}

/// What a client session is for, declared in the optional `AUTH_HELLO` role byte.
///
/// `Control` sessions carry RPCs, pushes, telemetry and media. `AdbBridge` sessions carry only
/// [`FrameKind::Stream`](crate::FrameKind::Stream) frames for the encrypted ADB bridge, so the
/// phone can keep them separate from the single live control session and bulk bridge traffic
/// never delays control heartbeats.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum SessionRole {
    #[default]
    Control = 0,
    AdbBridge = 1,
}

impl SessionRole {
    /// Strict: only `0` and `1` are accepted. Any other byte is rejected rather than
    /// treated as `Control`, so an unknown role can never be silently downgraded.
    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::Control),
            1 => Ok(Self::AdbBridge),
            other => Err(ProtocolError::InvalidSessionRole(other)),
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }
}

fn mac(
    secret: &[u8],
    ctx: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
    client_pub: &[u8; PUB_KEY_LEN],
    server_pub: &[u8; PUB_KEY_LEN],
    role: Option<SessionRole>,
) -> Result<HmacSha256, ProtocolError> {
    let mut m = HmacSha256::new_from_slice(secret)
        .map_err(|_| ProtocolError::Malformed("invalid session secret"))?;
    m.update(ctx);
    m.update(cn);
    m.update(sn);
    m.update(client_pub);
    m.update(server_pub);
    // Absent role keeps the transcript byte-identical to the pre-role v3 handshake.
    if let Some(role) = role {
        m.update(&[role.code()]);
    }
    Ok(m)
}

pub fn client_proof(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
    client_pub: &[u8; PUB_KEY_LEN],
    server_pub: &[u8; PUB_KEY_LEN],
) -> Result<[u8; MAC_LEN], ProtocolError> {
    client_proof_with_role(secret, cn, sn, client_pub, server_pub, None)
}

pub fn client_proof_with_role(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
    client_pub: &[u8; PUB_KEY_LEN],
    server_pub: &[u8; PUB_KEY_LEN],
    role: Option<SessionRole>,
) -> Result<[u8; MAC_LEN], ProtocolError> {
    Ok(mac(secret, CTX_C2S, cn, sn, client_pub, server_pub, role)?
        .finalize()
        .into_bytes()
        .into())
}

pub fn server_proof(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
    client_pub: &[u8; PUB_KEY_LEN],
    server_pub: &[u8; PUB_KEY_LEN],
) -> Result<[u8; MAC_LEN], ProtocolError> {
    server_proof_with_role(secret, cn, sn, client_pub, server_pub, None)
}

pub fn server_proof_with_role(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
    client_pub: &[u8; PUB_KEY_LEN],
    server_pub: &[u8; PUB_KEY_LEN],
    role: Option<SessionRole>,
) -> Result<[u8; MAC_LEN], ProtocolError> {
    Ok(mac(secret, CTX_S2C, cn, sn, client_pub, server_pub, role)?
        .finalize()
        .into_bytes()
        .into())
}

fn check_secret(secret: &[u8]) -> Result<(), ProtocolError> {
    if secret.len() < MIN_SECRET_LEN {
        Err(ProtocolError::Malformed("session secret too short"))
    } else {
        Ok(())
    }
}

fn peer_error_or(frame: &Frame, expected: FrameKind) -> Result<(), ProtocolError> {
    if frame.kind == FrameKind::AuthErr {
        let code = frame.payload.first().copied().unwrap_or(0);
        if code == AuthErrorCode::BadVersion as u8 {
            return Err(ProtocolError::ProtocolMismatch);
        }
        if code == AuthErrorCode::Paused as u8 {
            return Err(ProtocolError::PeerPaused);
        }
        return Err(ProtocolError::PeerRejected(code));
    }
    if frame.kind != expected {
        return Err(ProtocolError::UnexpectedFrame);
    }
    Ok(())
}

pub fn auth_err_frame(code: AuthErrorCode) -> Frame {
    Frame::new(FrameKind::AuthErr, 0, vec![code as u8])
}

/// Client side (macOS) of the v3 PFS handshake.
pub struct ClientHandshake {
    secret: Vec<u8>,
    cn: [u8; NONCE_LEN],
    sn: Option<[u8; NONCE_LEN]>,
    ephemeral: EphemeralKeypair,
    client_pub: [u8; PUB_KEY_LEN],
    server_pub: Option<[u8; PUB_KEY_LEN]>,
    /// `None` sends no role byte and keeps the original v3 transcript.
    role: Option<SessionRole>,
}

impl ClientHandshake {
    /// Returns the state machine and the `AUTH_HELLO` frame to send. Sends no role byte, so the
    /// bytes are identical to the pre-role v3 handshake and any paired phone accepts them.
    pub fn start(secret: &[u8], nonce: [u8; NONCE_LEN]) -> Result<(Self, Frame), ProtocolError> {
        let ephemeral = EphemeralKeypair::generate()?;
        Self::start_with_keypair(secret, nonce, ephemeral, None)
    }

    /// Declares `role` in `AUTH_HELLO` and binds it into both proofs. Only use this against a
    /// phone known to understand roles; older builds reject the extra byte as malformed.
    pub fn start_with_role(
        secret: &[u8],
        nonce: [u8; NONCE_LEN],
        role: SessionRole,
    ) -> Result<(Self, Frame), ProtocolError> {
        let ephemeral = EphemeralKeypair::generate()?;
        Self::start_with_keypair(secret, nonce, ephemeral, Some(role))
    }

    pub(crate) fn start_with_keypair(
        secret: &[u8],
        nonce: [u8; NONCE_LEN],
        ephemeral: EphemeralKeypair,
        role: Option<SessionRole>,
    ) -> Result<(Self, Frame), ProtocolError> {
        check_secret(secret)?;
        let client_pub = *ephemeral.public_key_bytes();
        let mut payload = Vec::with_capacity(1 + NONCE_LEN + PUB_KEY_LEN + 1);
        payload.push(PROTOCOL_VERSION);
        payload.extend_from_slice(&nonce);
        payload.extend_from_slice(&client_pub);
        if let Some(role) = role {
            payload.push(role.code());
        }
        let hs = Self {
            secret: secret.to_vec(),
            cn: nonce,
            sn: None,
            ephemeral,
            client_pub,
            server_pub: None,
            role,
        };
        Ok((hs, Frame::new(FrameKind::AuthHello, 0, payload)))
    }

    /// The role this client declared, defaulting to [`SessionRole::Control`].
    pub fn role(&self) -> SessionRole {
        self.role.unwrap_or_default()
    }

    pub fn on_challenge(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        peer_error_or(frame, FrameKind::AuthChallenge)?;
        let mut r = Reader::new(&frame.payload);
        let sn = r.array::<NONCE_LEN>()?;
        let raw_server_pub = r.array::<PUB_KEY_LEN>()?;
        r.finish()?;
        let server_pub = validate_public_key_bytes(&raw_server_pub)?;
        self.sn = Some(sn);
        self.server_pub = Some(server_pub);
        let proof = client_proof_with_role(
            &self.secret,
            &self.cn,
            &sn,
            &self.client_pub,
            &server_pub,
            self.role,
        )?;
        Ok(Frame::new(FrameKind::AuthHello, 0, proof.to_vec()).with_flags(FLAG_PROOF))
    }

    /// Verifies the server proof and, on success, returns the forward-secret AEAD session.
    pub fn on_ok(&self, frame: &Frame) -> Result<SessionCipher, ProtocolError> {
        peer_error_or(frame, FrameKind::AuthOk)?;
        let sn = self.sn.ok_or(ProtocolError::UnexpectedFrame)?;
        let server_pub = self.server_pub.ok_or(ProtocolError::UnexpectedFrame)?;
        let got = <[u8; MAC_LEN]>::try_from(frame.payload.as_slice())
            .map_err(|_| ProtocolError::Malformed("bad AUTH_OK length"))?;
        mac(&self.secret, CTX_S2C, &self.cn, &sn, &self.client_pub, &server_pub, self.role)?
            .verify_slice(&got)
            .map_err(|_| ProtocolError::AuthFailed)?;
        let shared = Zeroizing::new(self.ephemeral.diffie_hellman(&server_pub)?);
        derive_session_keys(&self.secret, &shared, &self.cn, &sn, Role::Client)
    }
}

impl Drop for ClientHandshake {
    fn drop(&mut self) {
        self.secret.zeroize();
        zeroize_bytes(&mut self.cn);
        if let Some(sn) = &mut self.sn {
            zeroize_bytes(sn);
        }
    }
}

/// Server side (Android companion; also used by transport tests).
pub struct ServerHandshake {
    secret: Vec<u8>,
    sn: [u8; NONCE_LEN],
    cn: Option<[u8; NONCE_LEN]>,
    ephemeral: EphemeralKeypair,
    server_pub: [u8; PUB_KEY_LEN],
    client_pub: Option<[u8; PUB_KEY_LEN]>,
    /// Exactly what the client sent: `None` when no role byte was present.
    role: Option<SessionRole>,
}

impl ServerHandshake {
    pub fn new(secret: &[u8], nonce: [u8; NONCE_LEN]) -> Result<Self, ProtocolError> {
        let ephemeral = EphemeralKeypair::generate()?;
        Self::new_with_keypair(secret, nonce, ephemeral)
    }

    pub(crate) fn new_with_keypair(
        secret: &[u8],
        nonce: [u8; NONCE_LEN],
        ephemeral: EphemeralKeypair,
    ) -> Result<Self, ProtocolError> {
        check_secret(secret)?;
        let server_pub = *ephemeral.public_key_bytes();
        Ok(Self {
            secret: secret.to_vec(),
            sn: nonce,
            cn: None,
            ephemeral,
            server_pub,
            client_pub: None,
            role: None,
        })
    }

    /// The role the client declared, defaulting to [`SessionRole::Control`] when absent.
    /// Only meaningful after [`ServerHandshake::on_hello`] has succeeded.
    pub fn role(&self) -> SessionRole {
        self.role.unwrap_or_default()
    }

    pub fn on_hello(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        if frame.kind != FrameKind::AuthHello || frame.flags & FLAG_PROOF != 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&frame.payload);
        let version = r.u8()?;
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let cn = r.array::<NONCE_LEN>()?;
        let raw_client_pub = r.array::<PUB_KEY_LEN>()?;
        // Optional trailing role byte. Absent is Control on the pre-role transcript; present is
        // strictly validated, and anything longer than one byte is malformed.
        let role = match r.rest() {
            [] => None,
            [code] => Some(SessionRole::from_code(*code)?),
            _ => return Err(ProtocolError::Malformed("trailing bytes")),
        };
        let client_pub = validate_public_key_bytes(&raw_client_pub)?;
        self.cn = Some(cn);
        self.client_pub = Some(client_pub);
        self.role = role;
        let mut challenge = Vec::with_capacity(NONCE_LEN + PUB_KEY_LEN);
        challenge.extend_from_slice(&self.sn);
        challenge.extend_from_slice(&self.server_pub);
        Ok(Frame::new(FrameKind::AuthChallenge, 0, challenge))
    }

    /// Verifies the client proof (constant time) and returns the `AUTH_OK` frame plus the
    /// forward-secret AEAD session. The caller must write `AUTH_OK` before switching to AEAD mode.
    pub fn on_proof(&mut self, frame: &Frame) -> Result<(Frame, SessionCipher), ProtocolError> {
        if frame.kind != FrameKind::AuthHello || frame.flags & FLAG_PROOF == 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let cn = self.cn.ok_or(ProtocolError::UnexpectedFrame)?;
        let client_pub = self.client_pub.ok_or(ProtocolError::UnexpectedFrame)?;
        let got = <[u8; MAC_LEN]>::try_from(frame.payload.as_slice())
            .map_err(|_| ProtocolError::Malformed("bad proof length"))?;
        mac(&self.secret, CTX_C2S, &cn, &self.sn, &client_pub, &self.server_pub, self.role)?
            .verify_slice(&got)
            .map_err(|_| ProtocolError::AuthFailed)?;
        let ok = server_proof_with_role(
            &self.secret,
            &cn,
            &self.sn,
            &client_pub,
            &self.server_pub,
            self.role,
        )?;
        let shared = Zeroizing::new(self.ephemeral.diffie_hellman(&client_pub)?);
        let cipher = derive_session_keys(&self.secret, &shared, &cn, &self.sn, Role::Server)?;
        Ok((Frame::new(FrameKind::AuthOk, 0, ok.to_vec()), cipher))
    }

    /// Frame to send to the peer when a handshake step failed.
    pub fn reject_frame(err: &ProtocolError) -> Frame {
        auth_err_frame(match err {
            ProtocolError::UnsupportedVersion(_) => AuthErrorCode::BadVersion,
            ProtocolError::AuthFailed => AuthErrorCode::BadProof,
            _ => AuthErrorCode::Malformed,
        })
    }
}

impl Drop for ServerHandshake {
    fn drop(&mut self) {
        self.secret.zeroize();
        zeroize_bytes(&mut self.sn);
        if let Some(cn) = &mut self.cn {
            zeroize_bytes(cn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecdh::hex_lower;
    use crate::frame::HEADER_LEN;

    const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
    const CN: [u8; 16] = [1; 16];
    const SN: [u8; 16] = [2; 16];

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
            .collect()
    }

    #[test]
    fn full_handshake_succeeds() {
        let (mut c, hello) = ClientHandshake::start(SECRET, CN).unwrap();
        assert_eq!(hello.payload.len(), 82);
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        assert_eq!(challenge.payload.len(), 81);
        let proof = c.on_challenge(&challenge).unwrap();
        let (ok, _server_cipher) = s.on_proof(&proof).unwrap();
        c.on_ok(&ok).unwrap();
    }

    #[test]
    fn ephemeral_keys_provide_pfs_across_sessions() {
        let (mut c1, h1) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s1 = ServerHandshake::new(SECRET, SN).unwrap();
        let ch1 = s1.on_hello(&h1).unwrap();
        let p1 = c1.on_challenge(&ch1).unwrap();
        let (ok1, mut sc1) = s1.on_proof(&p1).unwrap();
        let mut cc1 = c1.on_ok(&ok1).unwrap();

        // Identical secret and nonces, fresh ephemeral ECDH keys -> completely different AEAD keys.
        let (mut c2, h2) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s2 = ServerHandshake::new(SECRET, SN).unwrap();
        let ch2 = s2.on_hello(&h2).unwrap();
        let p2 = c2.on_challenge(&ch2).unwrap();
        let (ok2, mut sc2) = s2.on_proof(&p2).unwrap();
        let mut cc2 = c2.on_ok(&ok2).unwrap();

        let wire1 = cc1.encrypt_frame(&Frame::ping(1)).unwrap();
        let wire2 = cc2.encrypt_frame(&Frame::ping(1)).unwrap();
        assert_ne!(wire1, wire2);

        let h1_arr: [u8; HEADER_LEN] = wire1[..HEADER_LEN].try_into().unwrap();
        let h2_arr: [u8; HEADER_LEN] = wire2[..HEADER_LEN].try_into().unwrap();
        assert!(sc1.decrypt_frame(&h1_arr, &wire1[HEADER_LEN..]).is_ok());
        assert_eq!(
            sc2.decrypt_frame(&h1_arr, &wire1[HEADER_LEN..]),
            Err(ProtocolError::DecryptFailed)
        );
        assert!(sc2.decrypt_frame(&h2_arr, &wire2[HEADER_LEN..]).is_ok());
    }

    #[test]
    fn wrong_secret_is_rejected_by_server() {
        let (mut c, hello) = ClientHandshake::start(b"ffffffffffffffffffff", CN).unwrap();
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        let proof = c.on_challenge(&challenge).unwrap();
        assert!(matches!(s.on_proof(&proof), Err(ProtocolError::AuthFailed)));
        assert_eq!(
            ServerHandshake::reject_frame(&ProtocolError::AuthFailed).payload,
            vec![2]
        );
    }

    #[test]
    fn impostor_server_is_rejected_by_client() {
        let (mut c, hello) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s = ServerHandshake::new(b"ffffffffffffffffffff", SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        let proof = c.on_challenge(&challenge).unwrap();
        let fake = Frame::new(FrameKind::AuthOk, 0, vec![0; MAC_LEN]);
        assert!(s.on_proof(&proof).is_err());
        assert!(matches!(c.on_ok(&fake), Err(ProtocolError::AuthFailed)));
    }

    #[test]
    fn absent_role_keeps_the_pre_role_v3_hello_bytes_and_means_control() {
        let (_, plain) = ClientHandshake::start(SECRET, CN).unwrap();
        assert_eq!(plain.payload.len(), 1 + NONCE_LEN + PUB_KEY_LEN);
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        s.on_hello(&plain).unwrap();
        assert_eq!(s.role(), SessionRole::Control);
    }

    #[test]
    fn declared_role_round_trips_and_is_bound_into_both_proofs() {
        for role in [SessionRole::Control, SessionRole::AdbBridge] {
            let (mut c, hello) = ClientHandshake::start_with_role(SECRET, CN, role).unwrap();
            assert_eq!(hello.payload.len(), 1 + NONCE_LEN + PUB_KEY_LEN + 1);
            assert_eq!(*hello.payload.last().unwrap(), role.code());
            let mut s = ServerHandshake::new(SECRET, SN).unwrap();
            let challenge = s.on_hello(&hello).unwrap();
            assert_eq!(s.role(), role);
            assert_eq!(c.role(), role);
            let proof = c.on_challenge(&challenge).unwrap();
            let (ok, _) = s.on_proof(&proof).unwrap();
            // Both proofs verify only because both sides folded the same role byte in.
            c.on_ok(&ok).unwrap();
        }
    }

    /// An explicit `Control` byte and an absent byte are different transcripts, so a stripped or
    /// injected role byte fails authentication instead of silently downgrading the session.
    #[test]
    fn role_byte_cannot_be_stripped_or_injected() {
        let (mut c, hello) = ClientHandshake::start_with_role(SECRET, CN, SessionRole::AdbBridge).unwrap();
        let mut stripped = hello.clone();
        stripped.payload.pop();
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&stripped).unwrap();
        assert_eq!(s.role(), SessionRole::Control);
        let proof = c.on_challenge(&challenge).unwrap();
        assert!(matches!(s.on_proof(&proof), Err(ProtocolError::AuthFailed)));

        let (mut c2, plain) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut injected = plain;
        injected.payload.push(SessionRole::AdbBridge.code());
        let mut s2 = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge2 = s2.on_hello(&injected).unwrap();
        let proof2 = c2.on_challenge(&challenge2).unwrap();
        assert!(matches!(s2.on_proof(&proof2), Err(ProtocolError::AuthFailed)));
    }

    #[test]
    fn unknown_role_byte_is_rejected_not_defaulted() {
        for code in [2u8, 3, 0x7F, 0xFF] {
            let (_, hello) = ClientHandshake::start(SECRET, CN).unwrap();
            let mut tampered = hello;
            tampered.payload.push(code);
            let mut s = ServerHandshake::new(SECRET, SN).unwrap();
            assert_eq!(
                s.on_hello(&tampered),
                Err(ProtocolError::InvalidSessionRole(code)),
                "role {code} must be rejected"
            );
            assert_eq!(
                ServerHandshake::reject_frame(&ProtocolError::InvalidSessionRole(code)).payload,
                vec![AuthErrorCode::Malformed as u8]
            );
        }
    }

    #[test]
    fn more_than_one_trailing_byte_is_malformed() {
        let (_, hello) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut tampered = hello;
        tampered.payload.extend_from_slice(&[0, 0]);
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        assert_eq!(s.on_hello(&tampered), Err(ProtocolError::Malformed("trailing bytes")));
    }

    #[test]
    fn session_role_codes_are_stable() {
        assert_eq!(SessionRole::Control.code(), 0);
        assert_eq!(SessionRole::AdbBridge.code(), 1);
        assert_eq!(SessionRole::from_code(0), Ok(SessionRole::Control));
        assert_eq!(SessionRole::from_code(1), Ok(SessionRole::AdbBridge));
        assert_eq!(SessionRole::default(), SessionRole::Control);
    }

    #[test]
    fn paused_phone_is_reported_distinctly() {
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        assert_eq!(c.on_challenge(&auth_err_frame(AuthErrorCode::Paused)).unwrap_err(), ProtocolError::PeerPaused);
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        assert_eq!(c.on_challenge(&auth_err_frame(AuthErrorCode::BadProof)).unwrap_err(), ProtocolError::PeerRejected(2));
    }

    #[test]
    fn old_peers_are_rejected_with_protocol_mismatch() {
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        let err = c.on_challenge(&auth_err_frame(AuthErrorCode::BadVersion)).unwrap_err();
        assert_eq!(err, ProtocolError::ProtocolMismatch);

        // Both v1 and v2 clients send 17-byte AUTH_HELLO; server must answer BadVersion.
        for old_version in [1u8, 2u8, 9u8] {
            let mut s = ServerHandshake::new(SECRET, SN).unwrap();
            let mut payload = vec![old_version];
            payload.extend_from_slice(&CN);
            let err = s.on_hello(&Frame::new(FrameKind::AuthHello, 0, payload)).unwrap_err();
            assert_eq!(err, ProtocolError::UnsupportedVersion(old_version));
            assert_eq!(ServerHandshake::reject_frame(&err).payload, vec![1]);
        }
    }

    #[test]
    fn rejects_invalid_public_keys_in_hello_and_challenge() {
        let valid_kp = EphemeralKeypair::generate().unwrap();
        let valid_pub = *valid_kp.public_key_bytes();

        // Off-curve point (valid prefix 0x04, x=1, y=1 does not satisfy y^2 = x^3 - 3x + b).
        let mut off_curve = [0u8; 65];
        off_curve[0] = 0x04;
        off_curve[32] = 1;
        off_curve[64] = 1;

        // Zero point (0, 0) with 0x04 prefix.
        let mut zero_xy = [0u8; 65];
        zero_xy[0] = 0x04;

        // Compressed prefix (0x02) with 65 bytes or 33 bytes.
        let mut bad_prefix = valid_pub;
        bad_prefix[0] = 0x02;

        for bad_pub in [off_curve.as_slice(), zero_xy.as_slice(), bad_prefix.as_slice(), &valid_pub[..33]] {
            let mut s = ServerHandshake::new(SECRET, SN).unwrap();
            let mut hello_payload = vec![PROTOCOL_VERSION];
            hello_payload.extend_from_slice(&CN);
            hello_payload.extend_from_slice(bad_pub);
            assert!(
                s.on_hello(&Frame::new(FrameKind::AuthHello, 0, hello_payload)).is_err(),
                "server must reject invalid pubkey of len {}",
                bad_pub.len()
            );

            let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
            let mut ch_payload = SN.to_vec();
            ch_payload.extend_from_slice(bad_pub);
            assert!(
                c.on_challenge(&Frame::new(FrameKind::AuthChallenge, 0, ch_payload)).is_err(),
                "client must reject invalid pubkey of len {}",
                bad_pub.len()
            );
        }
    }

    #[test]
    fn transcript_tampering_breaks_proof() {
        let (mut c, mut hello) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        let proof = c.on_challenge(&challenge).unwrap();

        // Tamper client_pub in a second server's view -> proof doesn't match.
        let other_kp = EphemeralKeypair::generate().unwrap();
        hello.payload[1 + NONCE_LEN..].copy_from_slice(other_kp.public_key_bytes());
        let mut s2 = ServerHandshake::new(SECRET, SN).unwrap();
        let _ = s2.on_hello(&hello).unwrap();
        assert_eq!(s2.on_proof(&proof).err(), Some(ProtocolError::AuthFailed));
    }

    #[test]
    fn handshake_establishes_matching_directional_ciphers() {
        let (mut c, hello) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        let proof = c.on_challenge(&challenge).unwrap();
        let (ok, mut server) = s.on_proof(&proof).unwrap();
        let mut client = c.on_ok(&ok).unwrap();
        let wire = client.encrypt_frame(&Frame::ping(1)).unwrap();
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().unwrap();
        let got = server.decrypt_frame(&head, &wire[HEADER_LEN..]).unwrap();
        assert_eq!(got.kind, FrameKind::Ping);
    }

    #[test]
    fn peer_error_rejected() {
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        let err = c.on_challenge(&auth_err_frame(AuthErrorCode::BadProof)).unwrap_err();
        assert_eq!(err, ProtocolError::PeerRejected(2));
    }

    #[test]
    fn short_secret_refused() {
        assert!(ClientHandshake::start(b"short", CN).is_err());
        assert!(ServerHandshake::new(b"short", SN).is_err());
    }

    #[test]
    fn full_handshake_matches_pfs_v3_golden_vector() {
        let raw = unhex(include_str!("../testdata/pfs_v3_session.hex").trim());
        let key: [u8; 32] = raw[0..32].try_into().unwrap();
        let cn: [u8; 16] = raw[32..48].try_into().unwrap();
        let sn: [u8; 16] = raw[48..64].try_into().unwrap();
        let client_pub: [u8; 65] = raw[64..129].try_into().unwrap();
        let server_pub: [u8; 65] = raw[129..194].try_into().unwrap();
        let header: [u8; HEADER_LEN] = raw[226..238].try_into().unwrap();
        let n = u32::from_le_bytes(raw[238..242].try_into().unwrap()) as usize;
        let off = 242 + n;
        let plaintext = &raw[242..off];
        let expected_cp = &raw[off..off + 32];
        let expected_sp = &raw[off + 32..off + 64];
        let expected_frame = &raw[off + 128..];

        let c_kp = EphemeralKeypair::from_scalar_bytes(&[0x11; 32]).unwrap();
        let s_kp = EphemeralKeypair::from_scalar_bytes(&[0x22; 32]).unwrap();
        let (mut c, hello) = ClientHandshake::start_with_keypair(&key, cn, c_kp, None).unwrap();
        let mut s = ServerHandshake::new_with_keypair(&key, sn, s_kp).unwrap();

        assert_eq!(&hello.payload[1 + NONCE_LEN..], &client_pub);
        let challenge = s.on_hello(&hello).unwrap();
        assert_eq!(&challenge.payload[NONCE_LEN..], &server_pub);
        let proof = c.on_challenge(&challenge).unwrap();
        assert_eq!(hex_lower(&proof.payload), hex_lower(expected_cp));
        let (ok, mut server_cipher) = s.on_proof(&proof).unwrap();
        assert_eq!(hex_lower(&ok.payload), hex_lower(expected_sp));
        let mut client_cipher = c.on_ok(&ok).unwrap();

        let frame = Frame {
            flags: header[2] & !crate::FLAG_ENCRYPTED,
            kind: FrameKind::try_from(header[3]).unwrap(),
            stream_id: u32::from_le_bytes(header[4..8].try_into().unwrap()),
            payload: plaintext.to_vec(),
        };
        let wire = client_cipher.encrypt_frame(&frame).unwrap();
        assert_eq!(hex_lower(&wire), hex_lower(expected_frame));
        assert_eq!(server_cipher.decrypt_frame(&header, &wire[HEADER_LEN..]).unwrap(), frame);
    }
}
