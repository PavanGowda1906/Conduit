//! Mutual challenge-response session auth over a pre-shared session secret.
//!
//! ```text
//! client -> AUTH_HELLO      { version:u8, client_nonce[16] }
//! server -> AUTH_CHALLENGE  { server_nonce[16] }
//! client -> AUTH_HELLO|PROOF{ HMAC(secret, "conduit-c2s" || cn || sn) }
//! server -> AUTH_OK         { HMAC(secret, "conduit-s2c" || cn || sn) }   (or AUTH_ERR { code:u8 })
//! ```
//! The secret never crosses the wire; both sides prove possession of it.

use crate::aead::{derive_session_keys, Role, SessionCipher};
use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind};
use crate::wire::Reader;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroize;

/// Bumped to 2 when post-auth AEAD encryption became mandatory. Peers running the old plaintext
/// protocol are rejected during `AUTH_HELLO` instead of failing later on garbled frames.
pub const PROTOCOL_VERSION: u8 = 2;
pub const NONCE_LEN: usize = 16;
pub const MAC_LEN: usize = 32;
/// Flag on the second `AUTH_HELLO` marking it as the proof message.
pub const FLAG_PROOF: u8 = 0x01;
pub const MIN_SECRET_LEN: usize = 16;

const CTX_C2S: &[u8] = b"conduit-c2s";
const CTX_S2C: &[u8] = b"conduit-s2c";

type HmacSha256 = Hmac<Sha256>;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthErrorCode {
    BadVersion = 1,
    BadProof = 2,
    Malformed = 3,
}

pub fn new_nonce() -> Result<[u8; NONCE_LEN], ProtocolError> {
    let mut n = [0u8; NONCE_LEN];
    getrandom::getrandom(&mut n).map_err(|_| ProtocolError::Random)?;
    Ok(n)
}

fn mac(
    secret: &[u8],
    ctx: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
) -> Result<HmacSha256, ProtocolError> {
    let mut m = HmacSha256::new_from_slice(secret)
        .map_err(|_| ProtocolError::Malformed("invalid session secret"))?;
    m.update(ctx);
    m.update(cn);
    m.update(sn);
    Ok(m)
}

pub fn client_proof(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
) -> Result<[u8; MAC_LEN], ProtocolError> {
    Ok(mac(secret, CTX_C2S, cn, sn)?.finalize().into_bytes().into())
}

pub fn server_proof(
    secret: &[u8],
    cn: &[u8; NONCE_LEN],
    sn: &[u8; NONCE_LEN],
) -> Result<[u8; MAC_LEN], ProtocolError> {
    Ok(mac(secret, CTX_S2C, cn, sn)?.finalize().into_bytes().into())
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

/// Client side (macOS) of the handshake.
pub struct ClientHandshake {
    secret: Vec<u8>,
    cn: [u8; NONCE_LEN],
    sn: Option<[u8; NONCE_LEN]>,
}

impl ClientHandshake {
    /// Returns the state machine and the `AUTH_HELLO` frame to send.
    pub fn start(secret: &[u8], nonce: [u8; NONCE_LEN]) -> Result<(Self, Frame), ProtocolError> {
        check_secret(secret)?;
        let mut payload = vec![PROTOCOL_VERSION];
        payload.extend_from_slice(&nonce);
        let hs = Self { secret: secret.to_vec(), cn: nonce, sn: None };
        Ok((hs, Frame::new(FrameKind::AuthHello, 0, payload)))
    }

    pub fn on_challenge(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        peer_error_or(frame, FrameKind::AuthChallenge)?;
        let mut r = Reader::new(&frame.payload);
        let sn = r.array::<NONCE_LEN>()?;
        r.finish()?;
        self.sn = Some(sn);
        let proof = client_proof(&self.secret, &self.cn, &sn)?;
        Ok(Frame::new(FrameKind::AuthHello, 0, proof.to_vec()).with_flags(FLAG_PROOF))
    }

    /// Verifies the server proof and, on success, returns the established AEAD session.
    pub fn on_ok(&self, frame: &Frame) -> Result<SessionCipher, ProtocolError> {
        peer_error_or(frame, FrameKind::AuthOk)?;
        let sn = self.sn.ok_or(ProtocolError::UnexpectedFrame)?;
        let got = <[u8; MAC_LEN]>::try_from(frame.payload.as_slice())
            .map_err(|_| ProtocolError::Malformed("bad AUTH_OK length"))?;
        mac(&self.secret, CTX_S2C, &self.cn, &sn)?
            .verify_slice(&got).map_err(|_| ProtocolError::AuthFailed)?;
        derive_session_keys(&self.secret, &self.cn, &sn, Role::Client)
    }
}

impl Drop for ClientHandshake {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}

/// Server side (Android companion; also used by transport tests).
pub struct ServerHandshake {
    secret: Vec<u8>,
    sn: [u8; NONCE_LEN],
    cn: Option<[u8; NONCE_LEN]>,
}

impl ServerHandshake {
    pub fn new(secret: &[u8], nonce: [u8; NONCE_LEN]) -> Result<Self, ProtocolError> {
        check_secret(secret)?;
        Ok(Self { secret: secret.to_vec(), sn: nonce, cn: None })
    }

    pub fn on_hello(&mut self, frame: &Frame) -> Result<Frame, ProtocolError> {
        if frame.kind != FrameKind::AuthHello || frame.flags & FLAG_PROOF != 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&frame.payload);
        let version = r.u8()?;
        let cn = r.array::<NONCE_LEN>()?;
        r.finish()?;
        if version != PROTOCOL_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        self.cn = Some(cn);
        Ok(Frame::new(FrameKind::AuthChallenge, 0, self.sn.to_vec()))
    }

    /// Verifies the client proof (constant time) and returns the `AUTH_OK` frame plus the
    /// established AEAD session. The caller must write `AUTH_OK` before switching to AEAD mode.
    pub fn on_proof(&mut self, frame: &Frame) -> Result<(Frame, SessionCipher), ProtocolError> {
        if frame.kind != FrameKind::AuthHello || frame.flags & FLAG_PROOF == 0 {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let cn = self.cn.ok_or(ProtocolError::UnexpectedFrame)?;
        let got = <[u8; MAC_LEN]>::try_from(frame.payload.as_slice())
            .map_err(|_| ProtocolError::Malformed("bad proof length"))?;
        mac(&self.secret, CTX_C2S, &cn, &self.sn)?
            .verify_slice(&got)
            .map_err(|_| ProtocolError::AuthFailed)?;
        let ok = server_proof(&self.secret, &cn, &self.sn)?;
        let cipher = derive_session_keys(&self.secret, &cn, &self.sn, Role::Server)?;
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"0123456789abcdef0123456789abcdef";
    const CN: [u8; 16] = [1; 16];
    const SN: [u8; 16] = [2; 16];

    #[test]
    fn full_handshake_succeeds() {
        let (mut c, hello) = ClientHandshake::start(SECRET, CN).unwrap();
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let challenge = s.on_hello(&hello).unwrap();
        let proof = c.on_challenge(&challenge).unwrap();
        let (ok, _server_cipher) = s.on_proof(&proof).unwrap();
        c.on_ok(&ok).unwrap();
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
        // impostor cannot verify the proof, so it fabricates an OK
        let fake = Frame::new(FrameKind::AuthOk, 0, vec![0; MAC_LEN]);
        assert!(s.on_proof(&proof).is_err());
        assert!(matches!(c.on_ok(&fake), Err(ProtocolError::AuthFailed)));
    }

    #[test]
    fn old_peer_is_reported_as_a_protocol_mismatch() {
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        let err = c.on_challenge(&auth_err_frame(AuthErrorCode::BadVersion)).unwrap_err();
        assert_eq!(err, ProtocolError::ProtocolMismatch);

        // A version-1 client is rejected during AUTH_HELLO with the BadVersion code.
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let mut payload = vec![1u8];
        payload.extend_from_slice(&CN);
        let err = s.on_hello(&Frame::new(FrameKind::AuthHello, 0, payload)).unwrap_err();
        assert_eq!(err, ProtocolError::UnsupportedVersion(1));
        assert_eq!(ServerHandshake::reject_frame(&err).payload, vec![1]);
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
        let head: [u8; crate::HEADER_LEN] = wire[..crate::HEADER_LEN].try_into().unwrap();
        let got = server.decrypt_frame(&head, &wire[crate::HEADER_LEN..]).unwrap();
        assert_eq!(got.kind, FrameKind::Ping);
    }

    #[test]
    fn peer_error_and_bad_version() {
        let (mut c, _) = ClientHandshake::start(SECRET, CN).unwrap();
        let err = c.on_challenge(&auth_err_frame(AuthErrorCode::BadProof)).unwrap_err();
        assert_eq!(err, ProtocolError::PeerRejected(2));
        let mut s = ServerHandshake::new(SECRET, SN).unwrap();
        let mut payload = vec![9u8];
        payload.extend_from_slice(&CN);
        let bad = Frame::new(FrameKind::AuthHello, 0, payload);
        assert_eq!(s.on_hello(&bad), Err(ProtocolError::UnsupportedVersion(9)));
    }

    #[test]
    fn short_secret_refused() {
        assert!(ClientHandshake::start(b"short", CN).is_err());
    }

    /// Cross-language vector; the Kotlin test asserts the same bytes.
    #[test]
    fn golden_vectors() {
        let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(
            hex(&client_proof(SECRET, &CN, &SN).unwrap()),
            include_str!("../testdata/client_proof.hex").trim()
        );
        assert_eq!(
            hex(&server_proof(SECRET, &CN, &SN).unwrap()),
            include_str!("../testdata/server_proof.hex").trim()
        );
    }
}
