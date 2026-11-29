//! RPC request/response, push events and the `sys.hello` payload.
//!
//! * `RPC_REQUEST`  (stream_id = request id): `method:str | body...`
//! * `RPC_RESPONSE` (stream_id = request id): `status:u16 | body...`
//! * `PUSH`         (stream_id = 0):          `topic:str | body...`
//!
//! `str` is a `u16` little-endian length followed by UTF-8 bytes.

use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind};
use crate::wire::{put_string, Reader};

pub const METHOD_SYS_HELLO: &str = "sys.hello";
pub const MAX_NAME_LEN: usize = 128;
pub const MAX_TEXT_LEN: usize = 256;

pub const STATUS_OK: u16 = 200;
pub const STATUS_BAD_REQUEST: u16 = 400;
/// Storage permission missing or the path escapes the phone's storage jail.
pub const STATUS_FORBIDDEN: u16 = 403;
pub const STATUS_NOT_FOUND: u16 = 404;
/// The target exists but cannot be acted on (e.g. dismissing a non-clearable notification).
pub const STATUS_CONFLICT: u16 = 409;
/// The action's `PendingIntent` was cancelled by its app.
pub const STATUS_GONE: u16 = 410;
/// Read offset past the end of the file, or a write chunk out of sequence.
/// Request body exceeds the method's size cap (clipboard text / image).
pub const STATUS_PAYLOAD_TOO_LARGE: u16 = 413;
pub const STATUS_RANGE_NOT_SATISFIABLE: u16 = 416;
pub const STATUS_INTERNAL: u16 = 500;
/// A required phone capability is unavailable (e.g. notification listener not bound).
pub const STATUS_UNAVAILABLE: u16 = 503;
/// Not enough free space on the phone for the write.
pub const STATUS_INSUFFICIENT_STORAGE: u16 = 507;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcRequest {
    pub id: u32,
    pub method: String,
    pub body: Vec<u8>,
}

impl RpcRequest {
    pub fn to_frame(&self) -> Result<Frame, ProtocolError> {
        let mut p = Vec::with_capacity(2 + self.method.len() + self.body.len());
        put_string(&mut p, &self.method, MAX_NAME_LEN)?;
        p.extend_from_slice(&self.body);
        Ok(Frame::new(FrameKind::RpcRequest, self.id, p))
    }

    pub fn from_frame(f: &Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::RpcRequest {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let method = r.string(MAX_NAME_LEN)?;
        Ok(Self { id: f.stream_id, method, body: r.rest().to_vec() })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcResponse {
    pub id: u32,
    pub status: u16,
    pub body: Vec<u8>,
}

impl RpcResponse {
    pub fn to_frame(&self) -> Frame {
        let mut p = Vec::with_capacity(2 + self.body.len());
        p.extend_from_slice(&self.status.to_le_bytes());
        p.extend_from_slice(&self.body);
        Frame::new(FrameKind::RpcResponse, self.id, p)
    }

    pub fn from_frame(f: &Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::RpcResponse {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let status = r.u16()?;
        Ok(Self { id: f.stream_id, status, body: r.rest().to_vec() })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    pub topic: String,
    pub body: Vec<u8>,
}

impl Push {
    pub fn to_frame(&self) -> Result<Frame, ProtocolError> {
        let mut p = Vec::with_capacity(2 + self.topic.len() + self.body.len());
        put_string(&mut p, &self.topic, MAX_NAME_LEN)?;
        p.extend_from_slice(&self.body);
        Ok(Frame::new(FrameKind::Push, 0, p))
    }

    pub fn from_frame(f: &Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::Push {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let topic = r.string(MAX_NAME_LEN)?;
        Ok(Self { topic, body: r.rest().to_vec() })
    }
}

/// Body of the `sys.hello` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloInfo {
    pub protocol_version: u8,
    pub sdk_int: u32,
    pub app_version: String,
    pub device_model: String,
}

impl HelloInfo {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut p = vec![self.protocol_version];
        p.extend_from_slice(&self.sdk_int.to_le_bytes());
        put_string(&mut p, &self.app_version, MAX_TEXT_LEN)?;
        put_string(&mut p, &self.device_model, MAX_TEXT_LEN)?;
        Ok(p)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let info = Self {
            protocol_version: r.u8()?,
            sdk_int: r.u32()?,
            app_version: r.string(MAX_TEXT_LEN)?,
            device_model: r.string(MAX_TEXT_LEN)?,
        };
        r.finish()?;
        Ok(info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip() {
        let req = RpcRequest { id: 42, method: "files.list".into(), body: vec![1, 2, 3] };
        let f = req.to_frame().unwrap();
        assert_eq!(f.stream_id, 42);
        assert_eq!(RpcRequest::from_frame(&f).unwrap(), req);
    }

    #[test]
    fn response_and_push_roundtrip() {
        let resp = RpcResponse { id: 9, status: STATUS_OK, body: vec![7] };
        assert_eq!(RpcResponse::from_frame(&resp.to_frame()).unwrap(), resp);
        let push = Push { topic: "notif.posted".into(), body: vec![] };
        assert_eq!(Push::from_frame(&push.to_frame().unwrap()).unwrap(), push);
    }

    #[test]
    fn hello_roundtrip_and_golden() {
        let info = HelloInfo {
            protocol_version: 1,
            sdk_int: 35,
            app_version: "0.1.0".into(),
            device_model: "V2401".into(),
        };
        let bytes = info.encode().unwrap();
        assert_eq!(
            bytes,
            [1, 35, 0, 0, 0, 5, 0, b'0', b'.', b'1', b'.', b'0', 5, 0, b'V', b'2', b'4', b'0', b'1']
        );
        assert_eq!(HelloInfo::decode(&bytes).unwrap(), info);
    }

    #[test]
    fn malformed_inputs() {
        let mut f = RpcRequest { id: 1, method: "x".into(), body: vec![] }.to_frame().unwrap();
        f.payload = vec![0xFF, 0xFF];
        assert!(RpcRequest::from_frame(&f).is_err());
        assert!(HelloInfo::decode(&[1, 2]).is_err());
        let long = "a".repeat(MAX_NAME_LEN + 1);
        assert!(RpcRequest { id: 1, method: long, body: vec![] }.to_frame().is_err());
    }
}
