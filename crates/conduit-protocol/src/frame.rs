use crate::error::ProtocolError;

pub const MAGIC: u16 = 0x4332;
pub const HEADER_LEN: usize = 12;
/// Upper bound on a single frame payload (4 MiB).
/// Largest frame payload: an 8 MiB clipboard image plus its MIME type and framing slack.
pub const MAX_PAYLOAD: usize = 9 * 1024 * 1024;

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
        if payload_len as usize > MAX_PAYLOAD {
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

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(ProtocolError::PayloadTooLarge(self.payload.len()));
        }
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&MAGIC.to_le_bytes());
        out.push(self.flags);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.stream_id.to_le_bytes());
        out.extend_from_slice(&(self.payload.len() as u32).to_le_bytes());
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
    fn two_frames_back_to_back() {
        let mut b = Frame::ping(1).encode().unwrap();
        b.extend(Frame::pong(1).encode().unwrap());
        let (f1, n) = Frame::decode(&b).unwrap().unwrap();
        let (f2, _) = Frame::decode(&b[n..]).unwrap().unwrap();
        assert_eq!(f1.kind, FrameKind::Ping);
        assert_eq!(f2.kind, FrameKind::Pong);
    }
}
