//! Mandatory post-auth AEAD wire encryption: HKDF-SHA256 + ChaCha20-Poly1305 (Protocol v3 PFS).
//!
//! Key schedule (RFC 5869):
//!
//! ```text
//! salt  = client_nonce || server_nonce                  (32 bytes)
//! IKM   = session_key  || ecdh_shared_secret[32]
//! PRK   = HKDF-Extract(salt, IKM)
//! c2s   = HKDF-Expand(PRK, "conduit-v3-aead-c2s", 32)
//! s2c   = HKDF-Expand(PRK, "conduit-v3-aead-s2c", 32)
//! ```
//!
//! The client encrypts with `c2s` and decrypts with `s2c`; the server does the opposite.
//! Each direction has its own monotonic counter starting at zero. The 12-byte ChaCha20-Poly1305
//! nonce is `[0, 0, 0, 0] || counter.to_le_bytes()`.
//!
//! Post-auth frames keep the 12-byte header in the clear and authenticate it as AAD. The wire
//! `payload_len` is `plaintext.len() + 16` and the payload is `ciphertext || Poly1305 tag`.
//! Header fields (`magic`, `flags`, `kind`, `stream_id`, `payload_len`) are therefore tamper
//! evident, and every frame is bound to its direction and sequence counter.

use crate::error::ProtocolError;
use crate::frame::{Frame, Header, HEADER_LEN, MAX_PAYLOAD, TAG_LEN};
use chacha20poly1305::aead::{AeadInPlace, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce, Tag};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroize;

/// Frame flag set on every post-auth frame.
pub const FLAG_ENCRYPTED: u8 = 0x02;

/// Directional key length.
pub const KEY_LEN: usize = 32;
/// ChaCha20-Poly1305 nonce length.
pub const NONCE_LEN: usize = 12;

/// ASCII HKDF `info` labels for Protocol v3; changing them is a protocol break.
pub const INFO_C2S: &[u8] = b"conduit-v3-aead-c2s";
pub const INFO_S2C: &[u8] = b"conduit-v3-aead-s2c";

/// Which side of the tunnel this process is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Client,
    Server,
}

fn nonce_for(counter: u64) -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    nonce[4..].copy_from_slice(&counter.to_le_bytes());
    nonce
}

/// One direction of the session: a key and a monotonically increasing frame counter.
///
/// The key is zeroized on drop. The counter never wraps: reaching `u64::MAX` fails closed.
pub struct DirectionalCipher {
    key: [u8; KEY_LEN],
    counter: u64,
}

impl DirectionalCipher {
    fn new(key: [u8; KEY_LEN]) -> Self {
        Self { key, counter: 0 }
    }

    /// Validates the frame, reserves the next nonce and returns `(header, nonce)`.
    fn seal_header(&self, frame: &Frame) -> Result<([u8; HEADER_LEN], [u8; NONCE_LEN]), ProtocolError> {
        if frame.payload.len() > MAX_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(frame.payload.len()));
        }
        if self.counter == u64::MAX {
            return Err(ProtocolError::NonceExhausted);
        }
        let wire_len = frame.payload.len() + TAG_LEN;
        let wire_len = u32::try_from(wire_len)
            .map_err(|_| ProtocolError::PayloadTooLarge(frame.payload.len()))?;
        let flags = frame.flags | FLAG_ENCRYPTED;
        Ok((frame.wire_header(flags, wire_len), nonce_for(self.counter)))
    }

    /// Encrypts `frame` into a complete wire frame (`header || ciphertext || tag`).
    ///
    /// The output buffer is allocated once as `[header | payload]` and encrypted in place, so the
    /// payload is copied exactly once.
    pub fn seal_frame(&mut self, frame: &Frame) -> Result<Vec<u8>, ProtocolError> {
        let (header, nonce) = self.seal_header(frame)?;
        let mut out = Vec::with_capacity(HEADER_LEN + frame.payload.len() + TAG_LEN);
        out.extend_from_slice(&header);
        out.extend_from_slice(&frame.payload);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key));
        let tag = cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &header, &mut out[HEADER_LEN..])
            .map_err(|_| ProtocolError::EncryptFailed)?;
        out.extend_from_slice(&tag);
        self.counter += 1;
        Ok(out)
    }

    /// Encrypts `frame.payload` in place and appends the tag, so the payload becomes
    /// `ciphertext || tag` with no copy. Returns the 12-byte wire header to send in front of it.
    ///
    /// Writing `header` then `frame.payload` produces exactly the bytes of [`Self::seal_frame`].
    /// On error the payload is left as it was and the counter does not move.
    pub fn seal_in_place(&mut self, frame: &mut Frame) -> Result<[u8; HEADER_LEN], ProtocolError> {
        let (header, nonce) = self.seal_header(frame)?;
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key));
        let tag = cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &header, &mut frame.payload)
            .map_err(|_| ProtocolError::EncryptFailed)?;
        frame.payload.extend_from_slice(&tag);
        self.counter += 1;
        Ok(header)
    }

    /// Authenticates and decrypts one post-auth wire frame.
    ///
    /// `header` must be the exact 12 bytes read from the wire and `wire_payload` the exact
    /// `payload_len` bytes that followed it. Copies the payload once; the transport reader uses
    /// [`Self::open_frame_owned`], which decrypts in the read buffer instead.
    pub fn open_frame(
        &mut self,
        header: &[u8; HEADER_LEN],
        wire_payload: &[u8],
    ) -> Result<Frame, ProtocolError> {
        self.check_open(header, wire_payload.len())?;
        self.open_frame_owned(header, wire_payload.to_vec())
    }

    fn check_open(&self, header: &[u8; HEADER_LEN], wire_len: usize) -> Result<crate::frame::Header, ProtocolError> {
        let parsed = Header::parse(header)?;
        if parsed.flags & FLAG_ENCRYPTED == 0 {
            return Err(ProtocolError::MissingEncryption);
        }
        if wire_len < TAG_LEN {
            return Err(ProtocolError::Truncated);
        }
        if parsed.payload_len as usize != wire_len {
            return Err(ProtocolError::Malformed("payload length mismatch"));
        }
        if self.counter == u64::MAX {
            return Err(ProtocolError::NonceExhausted);
        }
        Ok(parsed)
    }

    /// Like [`Self::open_frame`], but takes the read buffer and decrypts it in place: the
    /// returned frame's payload is that same allocation, truncated by the tag.
    pub fn open_frame_owned(
        &mut self,
        header: &[u8; HEADER_LEN],
        mut wire_payload: Vec<u8>,
    ) -> Result<Frame, ProtocolError> {
        let parsed = self.check_open(header, wire_payload.len())?;
        let split = wire_payload.len() - TAG_LEN;
        let (body, tag) = wire_payload.split_at_mut(split);
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key));
        let nonce = nonce_for(self.counter);
        cipher
            .decrypt_in_place_detached(Nonce::from_slice(&nonce), header, body, Tag::from_slice(tag))
            .map_err(|_| ProtocolError::DecryptFailed)?;
        self.counter += 1;
        wire_payload.truncate(split);

        Ok(Frame {
            // The encryption bit is a wire concern; callers see the application flags only.
            flags: parsed.flags & !FLAG_ENCRYPTED,
            kind: parsed.kind,
            stream_id: parsed.stream_id,
            payload: wire_payload,
        })
    }
}

impl Drop for DirectionalCipher {
    fn drop(&mut self) {
        self.key.zeroize();
        self.counter = 0;
    }
}

/// Both directions of an authenticated session.
///
/// Handshake code returns this once mutual HMAC verification succeeds. The transport splits it
/// into send/receive halves so the reader and writer can run concurrently without locks.
pub struct SessionCipher {
    send: DirectionalCipher,
    recv: DirectionalCipher,
}

impl SessionCipher {
    /// Encrypts an outbound frame with the send direction.
    pub fn encrypt_frame(&mut self, frame: &Frame) -> Result<Vec<u8>, ProtocolError> {
        self.send.seal_frame(frame)
    }

    /// Decrypts an inbound frame with the receive direction.
    pub fn decrypt_frame(
        &mut self,
        header: &[u8; HEADER_LEN],
        wire_payload: &[u8],
    ) -> Result<Frame, ProtocolError> {
        self.recv.open_frame(header, wire_payload)
    }

    /// Splits the session into independent send/receive halves. Both zeroize on drop.
    pub fn split(self) -> (DirectionalCipher, DirectionalCipher) {
        (self.send, self.recv)
    }
}

/// Derives the raw directional keys `(c2s, s2c)` from the session secret, ephemeral ECDH shared
/// secret, and handshake nonces (`IKM = session_key || ecdh_shared_secret[32]`).
///
/// The combined IKM buffer is zeroized immediately after HKDF-Extract.
pub fn derive_directional_keys(
    secret: &[u8],
    ecdh_shared: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
) -> Result<([u8; KEY_LEN], [u8; KEY_LEN]), ProtocolError> {
    if secret.is_empty() {
        return Err(ProtocolError::Malformed("empty session secret"));
    }
    let mut salt = [0u8; 32];
    salt[..16].copy_from_slice(client_nonce);
    salt[16..].copy_from_slice(server_nonce);

    let mut ikm = Vec::with_capacity(secret.len() + ecdh_shared.len());
    ikm.extend_from_slice(secret);
    ikm.extend_from_slice(ecdh_shared);

    let (mut prk, hkdf) = Hkdf::<Sha256>::extract(Some(&salt), &ikm);
    ikm.zeroize();
    salt.zeroize();

    let mut c2s = [0u8; KEY_LEN];
    let mut s2c = [0u8; KEY_LEN];
    let res = hkdf
        .expand(INFO_C2S, &mut c2s)
        .and_then(|()| hkdf.expand(INFO_S2C, &mut s2c))
        .map_err(|_| ProtocolError::Malformed("hkdf expand failed"));
    prk.zeroize();
    res?;
    Ok((c2s, s2c))
}

/// Derives the forward-secret directional AEAD session cipher for `role`.
pub fn derive_session_keys(
    secret: &[u8],
    ecdh_shared: &[u8; 32],
    client_nonce: &[u8; 16],
    server_nonce: &[u8; 16],
    role: Role,
) -> Result<SessionCipher, ProtocolError> {
    let (mut c2s, mut s2c) = derive_directional_keys(secret, ecdh_shared, client_nonce, server_nonce)?;
    let (send, recv) = match role {
        Role::Client => (c2s, s2c),
        Role::Server => (s2c, c2s),
    };
    c2s.zeroize();
    s2c.zeroize();
    Ok(SessionCipher {
        send: DirectionalCipher::new(send),
        recv: DirectionalCipher::new(recv),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecdh::EphemeralKeypair;
    use crate::frame::{FrameKind, MAX_WIRE_PAYLOAD};

    const SECRET: [u8; 32] = [0x42; 32];
    const ECDH: [u8; 32] = [0x77; 32];
    const CN: [u8; 16] = [0x11; 16];
    const SN: [u8; 16] = [0x22; 16];

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn unhex(s: &str) -> Vec<u8> {
        assert!(s.len() % 2 == 0, "odd hex length");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
            .collect()
    }

    fn client_and_server() -> (SessionCipher, SessionCipher) {
        (
            derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Client).expect("client keys"),
            derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Server).expect("server keys"),
        )
    }

    /// Shared cross-language v3 PFS vector. Layout (little-endian lengths):
    ///
    /// ```text
    /// session_key[32] cn[16] sn[16]
    /// client_pub[65] server_pub[65] ecdh_shared_secret[32]
    /// header[12] plaintext_len:u32 plaintext[plaintext_len]
    /// client_proof[32] server_proof[32] c2s_key[32] s2c_key[32]
    /// sealed_counter0_frame[12 + plaintext_len + 16]
    /// ```
    #[test]
    fn golden_v3_vector_matches_android() {
        let raw = unhex(include_str!("../testdata/pfs_v3_session.hex").trim());
        let key: [u8; 32] = raw[0..32].try_into().expect("key");
        let cn: [u8; 16] = raw[32..48].try_into().expect("cn");
        let sn: [u8; 16] = raw[48..64].try_into().expect("sn");
        let client_pub: [u8; 65] = raw[64..129].try_into().expect("client_pub");
        let server_pub: [u8; 65] = raw[129..194].try_into().expect("server_pub");
        let ecdh_shared: [u8; 32] = raw[194..226].try_into().expect("ecdh_shared");
        let header: [u8; HEADER_LEN] = raw[226..238].try_into().expect("header");
        let n = u32::from_le_bytes(raw[238..242].try_into().expect("len")) as usize;
        let off = 242 + n;
        let plaintext = &raw[242..off];
        let expected_client_proof = &raw[off..off + 32];
        let expected_server_proof = &raw[off + 32..off + 64];
        let expected_c2s = &raw[off + 64..off + 96];
        let expected_s2c = &raw[off + 96..off + 128];
        let expected_frame = &raw[off + 128..];

        // Also assert deterministic P-256 scalar derivation matches client_pub / server_pub / shared.
        let c_kp = EphemeralKeypair::from_scalar_bytes(&[0x11; 32]).expect("client kp");
        let s_kp = EphemeralKeypair::from_scalar_bytes(&[0x22; 32]).expect("server kp");
        assert_eq!(c_kp.public_key_bytes(), &client_pub);
        assert_eq!(s_kp.public_key_bytes(), &server_pub);
        assert_eq!(c_kp.diffie_hellman(&server_pub).expect("c ecdh"), ecdh_shared);
        assert_eq!(s_kp.diffie_hellman(&client_pub).expect("s ecdh"), ecdh_shared);

        assert_eq!(
            hex(&crate::auth::client_proof(&key, &cn, &sn, &client_pub, &server_pub).expect("cp")),
            hex(expected_client_proof),
            "client_proof"
        );
        assert_eq!(
            hex(&crate::auth::server_proof(&key, &cn, &sn, &client_pub, &server_pub).expect("sp")),
            hex(expected_server_proof),
            "server_proof"
        );

        let (c2s, s2c) = derive_directional_keys(&key, &ecdh_shared, &cn, &sn).expect("hkdf");
        assert_eq!(hex(&c2s), hex(expected_c2s), "c2s key");
        assert_eq!(hex(&s2c), hex(expected_s2c), "s2c key");
        assert_ne!(c2s, s2c, "directional keys must differ");

        let mut client = derive_session_keys(&key, &ecdh_shared, &cn, &sn, Role::Client).expect("client");
        let mut server = derive_session_keys(&key, &ecdh_shared, &cn, &sn, Role::Server).expect("server");

        let frame = Frame {
            flags: header[2] & !FLAG_ENCRYPTED,
            kind: FrameKind::try_from(header[3]).expect("kind"),
            stream_id: u32::from_le_bytes(header[4..8].try_into().expect("stream")),
            payload: plaintext.to_vec(),
        };
        let sealed = client.encrypt_frame(&frame).expect("seal");
        assert_eq!(hex(&sealed), hex(expected_frame), "counter-0 c2s wire frame");
        assert_eq!(server.decrypt_frame(&header, &sealed[HEADER_LEN..]).expect("open"), frame);

        let reply = Frame::new(FrameKind::Push, 9, vec![7, 8, 9]);
        let sealed_reply = server.encrypt_frame(&reply).expect("seal reply");
        let reply_head: [u8; HEADER_LEN] = sealed_reply[..HEADER_LEN].try_into().expect("head");
        assert_eq!(
            client.decrypt_frame(&reply_head, &sealed_reply[HEADER_LEN..]).expect("open reply"),
            reply
        );
    }

    #[test]
    fn counter_progresses_across_frames() {
        let (mut client, mut server) = client_and_server();
        let frames = vec![
            Frame::ping(1),
            Frame::pong(1),
            Frame::new(FrameKind::Push, 0xDEADBEEF, b"hello".to_vec()),
            Frame::new(FrameKind::RpcRequest, 7, vec![0u8; 4096]),
        ];
        for frame in frames {
            let wire = client.encrypt_frame(&frame).expect("seal");
            assert_eq!(wire[2] & FLAG_ENCRYPTED, FLAG_ENCRYPTED);
            assert_eq!(wire.len(), HEADER_LEN + frame.payload.len() + TAG_LEN);
            let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
            let got = server.decrypt_frame(&head, &wire[HEADER_LEN..]).expect("open");
            assert_eq!(got.kind, frame.kind);
            assert_eq!(got.stream_id, frame.stream_id);
            assert_eq!(got.payload, frame.payload);
        }
    }

    #[test]
    fn empty_ping_and_pong_encrypt_to_a_tag() {
        let (mut client, mut server) = client_and_server();
        for frame in [Frame::ping(3), Frame::pong(3)] {
            let wire = client.encrypt_frame(&frame).expect("seal");
            assert_eq!(wire.len(), HEADER_LEN + TAG_LEN);
            let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
            assert_eq!(u32::from_le_bytes(head[8..12].try_into().expect("len")), TAG_LEN as u32);
            assert_eq!(server.decrypt_frame(&head, &wire[HEADER_LEN..]).expect("open"), frame);
        }
    }

    #[test]
    fn large_payload_at_the_plaintext_ceiling() {
        let (mut client, mut server) = client_and_server();
        let frame = Frame::new(FrameKind::Push, 1, vec![0xAB; MAX_PAYLOAD]);
        let wire = client.encrypt_frame(&frame).expect("seal");
        assert_eq!(wire.len(), HEADER_LEN + MAX_WIRE_PAYLOAD);
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        let got = server.decrypt_frame(&head, &wire[HEADER_LEN..]).expect("open");
        assert_eq!(got.payload.len(), MAX_PAYLOAD);
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"secret".to_vec())).expect("seal");
        let mut bad = wire.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0x01;
        let head: [u8; HEADER_LEN] = bad[..HEADER_LEN].try_into().expect("head");
        assert_eq!(server.decrypt_frame(&head, &bad[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
    }

    #[test]
    fn tampered_header_aad_is_rejected() {
        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"secret".to_vec())).expect("seal");
        for offset in [2usize, 3, 4, 8] {
            let mut bad = wire.clone();
            bad[offset] ^= 0x01;
            let head: [u8; HEADER_LEN] = bad[..HEADER_LEN].try_into().expect("head");
            let got = server.decrypt_frame(&head, &bad[HEADER_LEN..]);
            assert!(got.is_err(), "header byte {offset} must be authenticated");
        }
    }

    #[test]
    fn missing_encrypted_flag_is_rejected() {
        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"x".to_vec())).expect("seal");
        let mut head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        head[2] &= !FLAG_ENCRYPTED;
        assert_eq!(server.decrypt_frame(&head, &wire[HEADER_LEN..]), Err(ProtocolError::MissingEncryption));
    }

    #[test]
    fn short_payload_is_rejected() {
        let (_client, mut server) = client_and_server();
        let frame = Frame::new(FrameKind::Ping, 1, Vec::new());
        let mut head = frame.wire_header(FLAG_ENCRYPTED, (TAG_LEN - 1) as u32);
        assert_eq!(server.decrypt_frame(&head, &[0u8; TAG_LEN - 1]), Err(ProtocolError::Truncated));
        head[8..12].copy_from_slice(&(TAG_LEN as u32).to_le_bytes());
        assert_eq!(server.decrypt_frame(&head, &[0u8; TAG_LEN]), Err(ProtocolError::DecryptFailed));
    }

    #[test]
    fn replay_and_out_of_order_frames_are_rejected() {
        let (mut client, mut server) = client_and_server();
        let first = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"one".to_vec())).expect("seal");
        let second = client.encrypt_frame(&Frame::new(FrameKind::Push, 2, b"two".to_vec())).expect("seal");
        let head1: [u8; HEADER_LEN] = first[..HEADER_LEN].try_into().expect("head");
        let head2: [u8; HEADER_LEN] = second[..HEADER_LEN].try_into().expect("head");
        server.decrypt_frame(&head1, &first[HEADER_LEN..]).expect("first");
        assert_eq!(server.decrypt_frame(&head1, &first[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
        server.decrypt_frame(&head2, &second[HEADER_LEN..]).expect("second");
        assert_eq!(server.decrypt_frame(&head2, &second[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
    }

    #[test]
    fn cross_direction_reflection_is_rejected() {
        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"reflect".to_vec())).expect("seal");
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        assert_eq!(client.decrypt_frame(&head, &wire[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
        let reply = server.encrypt_frame(&Frame::new(FrameKind::Push, 2, b"reply".to_vec())).expect("seal");
        let rhead: [u8; HEADER_LEN] = reply[..HEADER_LEN].try_into().expect("head");
        assert_eq!(server.decrypt_frame(&rhead, &reply[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
    }

    #[test]
    fn wrong_key_or_ecdh_is_rejected() {
        let mut client = derive_session_keys(&SECRET, &ECDH, &CN, &SN, Role::Client).expect("client");
        let mut other_secret = derive_session_keys(&[0x43; 32], &ECDH, &CN, &SN, Role::Server).expect("other");
        let mut other_ecdh = derive_session_keys(&SECRET, &[0x78; 32], &CN, &SN, Role::Server).expect("other_ecdh");
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"x".to_vec())).expect("seal");
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        assert_eq!(other_secret.decrypt_frame(&head, &wire[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
        assert_eq!(other_ecdh.decrypt_frame(&head, &wire[HEADER_LEN..]), Err(ProtocolError::DecryptFailed));
    }

    /// Task 8: the in-place paths produce and accept the same bytes as the copying ones.
    #[test]
    fn in_place_seal_and_open_match_the_copying_paths() {
        let (mut a, _) = client_and_server();
        let (mut b, mut server) = client_and_server();
        for (i, len) in [0usize, 1, 16, 4096, 300_000].into_iter().enumerate() {
            let frame = Frame::new(FrameKind::RpcRequest, i as u32 + 1, (0..len).map(|x| x as u8).collect());
            let copied = a.encrypt_frame(&frame).expect("seal");
            let mut owned = frame.clone();
            let head = b.send.seal_in_place(&mut owned).expect("seal in place");
            let mut joined = head.to_vec();
            joined.extend_from_slice(&owned.payload);
            assert_eq!(joined, copied, "byte-identical wire frame for len {len}");
            let opened = server.recv.open_frame_owned(&head, owned.payload).expect("open owned");
            assert_eq!(opened, frame);
        }
    }

    #[test]
    fn in_place_open_rejects_tampering_and_keeps_the_counter() {
        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::new(FrameKind::Push, 1, b"secret".to_vec())).expect("seal");
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        let mut bad = wire[HEADER_LEN..].to_vec();
        bad[0] ^= 0x01;
        assert_eq!(server.recv.open_frame_owned(&head, bad), Err(ProtocolError::DecryptFailed));
        // A failed open does not consume the nonce: the genuine frame still opens.
        let ok = server.recv.open_frame_owned(&head, wire[HEADER_LEN..].to_vec()).expect("genuine");
        assert_eq!(ok.payload, b"secret");
        let mut clear = head;
        clear[2] &= !FLAG_ENCRYPTED;
        assert_eq!(
            server.recv.open_frame_owned(&clear, wire[HEADER_LEN..].to_vec()),
            Err(ProtocolError::MissingEncryption)
        );
    }

    #[test]
    fn in_place_seal_fails_closed_without_touching_the_payload() {
        let mut cipher = DirectionalCipher::new([0x5A; KEY_LEN]);
        cipher.counter = u64::MAX;
        let mut f = Frame::new(FrameKind::Push, 1, b"plain".to_vec());
        assert_eq!(cipher.seal_in_place(&mut f), Err(ProtocolError::NonceExhausted));
        assert_eq!(f.payload, b"plain");
        let mut big = Frame::new(FrameKind::Push, 1, vec![0; MAX_PAYLOAD + 1]);
        assert!(matches!(DirectionalCipher::new([1; KEY_LEN]).seal_in_place(&mut big), Err(ProtocolError::PayloadTooLarge(_))));
    }

    #[test]
    fn counter_overflow_fails_closed() {
        let mut cipher = DirectionalCipher::new([0x5A; KEY_LEN]);
        cipher.counter = u64::MAX;
        let err = cipher.seal_frame(&Frame::ping(1)).expect_err("must fail closed");
        assert_eq!(err, ProtocolError::NonceExhausted);

        let (mut client, mut server) = client_and_server();
        let wire = client.encrypt_frame(&Frame::ping(1)).expect("seal");
        server.recv.counter = u64::MAX;
        let head: [u8; HEADER_LEN] = wire[..HEADER_LEN].try_into().expect("head");
        assert_eq!(server.decrypt_frame(&head, &wire[HEADER_LEN..]), Err(ProtocolError::NonceExhausted));
    }
}
