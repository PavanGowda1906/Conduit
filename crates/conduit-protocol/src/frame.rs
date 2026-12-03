use crate::error::ProtocolError;

pub const MAGIC: u16 = 0x4332;
pub const HEADER_LEN: usize = 12;
/// Upper bound on a single plaintext frame payload.
/// Largest frame payload: an 8 MiB clipboard image plus its MIME type and framing slack.
pub const MAX_PAYLOAD: usize = 9 * 1024 * 1024;
/// Poly1305 authentication tag appended to every post-auth frame.
pub const TAG_LEN: usize = 16;
/// Upper bound on a post-auth wire payload: plaintext plus the AEAD tag.
pub const MAX_WIRE_PAYLOAD: usize = MAX_PAYLOAD + TAG_LEN;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FrameKind {
    AuthHello = 1,
    AuthChallenge = 2,
    AuthOk = 3,
    AuthErr = 4,
    Ping = 5,
    Pong = 6,
    RpcRequest = 7,
    RpcResponse = 8,
    Push = 9,
    PairHello = 10,
    PairChallenge = 11,
    PairConfirm = 12,
    PairOk = 13,
    PairErr = 14,
    /// Phone -> Mac H.264 access unit (`media::MediaChunk`), sealed like every post-auth frame.
    Media = 15,
    /// Lossless bidirectional byte stream (`stream::StreamMessage`) for the encrypted ADB bridge.
    /// Unlike [`FrameKind::Media`] these frames are never dropped; flow is paced by credits.
    Stream = 16,
}

impl TryFrom<u8> for FrameKind {
    type Error = ProtocolError;
    fn try_from(v: u8) -> Result<Self, ProtocolError> {
        Ok(match v {
            1 => Self::AuthHello,
            2 => Self::AuthChallenge,
            3 => Self::AuthOk,
            4 => Self::AuthErr,
            5 => Self::Ping,
            6 => Self::Pong,
            7 => Self::RpcRequest,
            8 => Self::RpcResponse,
            9 => Self::Push,
            10 => Self::PairHello,
            11 => Self::PairChallenge,
            12 => Self::PairConfirm,
            13 => Self::PairOk,
            14 => Self::PairErr,
            15 => Self::Media,
            16 => Self::Stream,
            other => return Err(ProtocolError::UnknownKind(other)),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub flags: u8,
    pub kind: FrameKind,
    pub stream_id: u32,
    pub payload_len: u32,
}

impl Header {
    pub fn parse(buf: &[u8; HEADER_LEN]) -> Result<Self, ProtocolError> {
        let magic = u16::from_le_bytes([buf[0], buf[1]]);
        if magic != MAGIC {
            return Err(ProtocolError::BadMagic(magic));
        }
        let kind = FrameKind::try_from(buf[3])?;
        let payload_len = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
        // Post-auth frames carry `plaintext_len + TAG_LEN`; the pre-auth cap is enforced by the
        // transport reader before any payload is allocated.
        if payload_len as usize > MAX_WIRE_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(payload_len as usize));
        }
        Ok(Self {
            flags: buf[2],
            kind,
            stream_id: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            payload_len,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub flags: u8,
    pub kind: FrameKind,
    pub stream_id: u32,
    pub payload: Vec<u8>,
}

impl Frame {
    pub fn new(kind: FrameKind, stream_id: u32, payload: Vec<u8>) -> Self {
        Self { flags: 0, kind, stream_id, payload }
    }

    pub fn with_flags(mut self, flags: u8) -> Self {
        self.flags = flags;
        self
    }

    pub fn ping(stream_id: u32) -> Self {
        Self::new(FrameKind::Ping, stream_id, Vec::new())
    }

    pub fn pong(stream_id: u32) -> Self {
        Self::new(FrameKind::Pong, stream_id, Vec::new())
    }

    /// Builds the exact 12-byte wire header for this frame.
    ///
    /// `payload_len` is the on-wire payload length, which for encrypted frames is
    /// `plaintext.len() + TAG_LEN`. The AEAD authenticates these exact bytes as AAD.
    pub fn wire_header(&self, flags: u8, payload_len: u32) -> [u8; HEADER_LEN] {
        let mut head = [0u8; HEADER_LEN];
        head[0..2].copy_from_slice(&MAGIC.to_le_bytes());
        head[2] = flags;
        head[3] = self.kind as u8;
        head[4..8].copy_from_slice(&self.stream_id.to_le_bytes());
        head[8..12].copy_from_slice(&payload_len.to_le_bytes());
        head
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(self.payload.len()));
        }
        let head = self.wire_header(self.flags, self.payload.len() as u32);
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&head);
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    /// Decode one frame from the front of `buf`.
    /// Returns `Ok(None)` if more bytes are needed, else the frame and bytes consumed.
    pub fn decode(buf: &[u8]) -> Result<Option<(Frame, usize)>, ProtocolError> {
        if buf.len() < HEADER_LEN {
            return Ok(None);
        }
        let mut head = [0u8; HEADER_LEN];
        head.copy_from_slice(&buf[..HEADER_LEN]);
        let header = Header::parse(&head)?;
        // `Frame::decode` only handles plaintext frames; encrypted payloads are opened by
        // `aead::DirectionalCipher::open_frame`.
        if header.payload_len as usize > MAX_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(header.payload_len as usize));
        }
        let total = HEADER_LEN + header.payload_len as usize;
        if buf.len() < total {
            return Ok(None);
        }
        Ok(Some((
            Frame {
                flags: header.flags,
                kind: header.kind,
                stream_id: header.stream_id,
                payload: buf[HEADER_LEN..total].to_vec(),
            },
            total,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_ping_bytes() {
        let bytes = Frame::ping(7).encode().unwrap();
        assert_eq!(bytes, [0x32, 0x43, 0, 5, 7, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn roundtrip_with_payload() {
        let f = Frame::new(FrameKind::Push, 0xDEADBEEF, vec![1, 2, 3]).with_flags(0x80);
        let bytes = f.encode().unwrap();
        let (decoded, used) = Frame::decode(&bytes).unwrap().unwrap();
        assert_eq!(decoded, f);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn partial_input_needs_more() {
        let bytes = Frame::new(FrameKind::Push, 1, vec![9; 10]).encode().unwrap();
        for cut in 0..bytes.len() {
            assert_eq!(Frame::decode(&bytes[..cut]).unwrap(), None);
        }
    }

    #[test]
    fn rejects_bad_magic_kind_and_oversize() {
        let mut b = Frame::ping(1).encode().unwrap();
        b[0] = 0;
        assert!(matches!(Frame::decode(&b), Err(ProtocolError::BadMagic(_))));
        let mut b = Frame::ping(1).encode().unwrap();
        b[3] = 99;
        assert_eq!(Frame::decode(&b), Err(ProtocolError::UnknownKind(99)));
        let mut b = Frame::ping(1).encode().unwrap();
        b[8..12].copy_from_slice(&((MAX_PAYLOAD as u32) + 1).to_le_bytes());
        assert!(matches!(Frame::decode(&b), Err(ProtocolError::PayloadTooLarge(_))));
        let big = Frame::new(FrameKind::Push, 1, vec![0; MAX_PAYLOAD + 1]);
        assert!(big.encode().is_err());
    }

    #[test]
    fn header_allows_the_aead_tag_but_plaintext_decode_does_not() {
        let f = Frame::ping(1);
        let head = f.wire_header(0x02, MAX_WIRE_PAYLOAD as u32);
        assert!(Header::parse(&head).is_ok());
        let mut too_big = head;
        too_big[8..12].copy_from_slice(&((MAX_WIRE_PAYLOAD as u32) + 1).to_le_bytes());
        assert!(matches!(Header::parse(&too_big), Err(ProtocolError::PayloadTooLarge(_))));
    }

    #[test]
    fn two_frames_back_to_back() {
        let mut b = Frame::ping(1).encode().unwrap();
        b.extend(Frame::pong(1).encode().unwrap());
        let (f1, n) = Frame::decode(&b).unwrap().unwrap();
        let (f2, _) = Frame::decode(&b[n..]).unwrap().unwrap();
        assert_eq!(f1.kind, FrameKind::Ping);
        assert_eq!(f2.kind, FrameKind::Pong);
    }
}
