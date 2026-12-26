//! RPC request/response, push events and the `sys.hello` payload.
//!
//! * `RPC_REQUEST`  (stream_id = request id): `method:str | body...`
//! * `RPC_RESPONSE` (stream_id = request id): `status:u16 | body...`
//! * `PUSH`         (stream_id = 0):          `topic:str | body...`
//!
//! `str` is a `u16` little-endian length followed by UTF-8 bytes.

use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind, TAG_LEN};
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
/// Read offset past the end of the file, or a write chunk out of sequence.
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
        // Room for the AEAD tag too, so the writer seals this buffer in place without growing it.
        let mut p = Vec::with_capacity(2 + self.method.len() + self.body.len() + TAG_LEN);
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

    /// Like [`Self::from_frame`], but reuses the frame's buffer for `body` (no copy, no allocation).
    pub fn from_frame_owned(f: Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::RpcRequest {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let method = r.string(MAX_NAME_LEN)?;
        let used = f.payload.len() - r.rest_len();
        Ok(Self { id: f.stream_id, method, body: strip_prefix(f.payload, used) })
    }
}

/// Drops the first `n` bytes in place (a `memmove`, no new allocation).
fn strip_prefix(mut payload: Vec<u8>, n: usize) -> Vec<u8> {
    payload.drain(..n.min(payload.len()));
    payload
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcResponse {
    pub id: u32,
    pub status: u16,
    pub body: Vec<u8>,
}

impl RpcResponse {
    pub fn to_frame(&self) -> Frame {
        let mut p = Vec::with_capacity(2 + self.body.len() + TAG_LEN);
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

    /// Like [`Self::from_frame`], but reuses the frame's buffer for `body` (no copy, no allocation).
    pub fn from_frame_owned(f: Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::RpcResponse {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let status = r.u16()?;
        Ok(Self { id: f.stream_id, status, body: strip_prefix(f.payload, 2) })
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

    /// Like [`Self::from_frame`], but reuses the frame's buffer for `body` (no copy, no allocation).
    pub fn from_frame_owned(f: Frame) -> Result<Self, ProtocolError> {
        if f.kind != FrameKind::Push {
            return Err(ProtocolError::UnexpectedFrame);
        }
        let mut r = Reader::new(&f.payload);
        let topic = r.string(MAX_NAME_LEN)?;
        let used = f.payload.len() - r.rest_len();
        Ok(Self { topic, body: strip_prefix(f.payload, used) })
    }
}

/// Body of the `sys.hello` response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloInfo {
    pub protocol_version: u8,
    pub sdk_int: u32,
    pub app_version: String,
    pub device_model: String,
    /// Explicit capabilities and bridge status. `None` from a phone that predates them, so the
    /// Mac never has to guess support from `app_version`.
    pub features: Option<PeerFeatures>,
}

/// `AUTH_HELLO` understands the optional session role byte ([`crate::SessionRole`]).
pub const CAP_SESSION_ROLES: u32 = 1 << 0;
/// The phone serves `AdbBridge` sessions and the `adb.bridge.*` calls.
pub const CAP_ADB_BRIDGE: u32 = 1 << 1;
/// The phone serves `media.touch` and `media.scroll` (live pointer input for the wireless mirror).
pub const CAP_LIVE_INPUT: u32 = 1 << 2;
/// The phone types into the focused text field: `media.key`, `media.text`, `media.edit` (Android 13+).
pub const CAP_KEYBOARD: u32 = 1 << 3;
/// The phone serves `player.*` and pushes `telemetry.player` (the playing app's own controls).
pub const CAP_PLAYER: u32 = 1 << 4;

/// Optional `sys.hello` tail: `capabilities u32 | AdbBridgeStatus`.
///
/// Unknown capability bits are kept as sent and ignored, so a newer phone can advertise more
/// without breaking this Mac. The bridge status is validated strictly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PeerFeatures {
    pub capabilities: u32,
    pub adb_bridge: crate::adb_bridge::AdbBridgeStatus,
}

impl PeerFeatures {
    pub const WIRE_LEN: usize = 4 + crate::adb_bridge::AdbBridgeStatus::WIRE_LEN;

    /// True only when the phone advertises both pieces the bridge needs.
    pub fn supports_adb_bridge(&self) -> bool {
        let needed = CAP_SESSION_ROLES | CAP_ADB_BRIDGE;
        self.capabilities & needed == needed
    }

    /// True when the phone replays live pointer input (`media.touch` / `media.scroll`).
    pub fn supports_live_input(&self) -> bool {
        self.capabilities & CAP_LIVE_INPUT != 0
    }

    /// True when the phone accepts typing (`media.key` / `media.text` / `media.edit`).
    pub fn supports_keyboard(&self) -> bool {
        self.capabilities & CAP_KEYBOARD != 0
    }

    /// True when the phone reports the playing app's own controls (`player.*`).
    pub fn supports_player(&self) -> bool {
        self.capabilities & CAP_PLAYER != 0
    }
}

impl HelloInfo {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut p = vec![self.protocol_version];
        p.extend_from_slice(&self.sdk_int.to_le_bytes());
        put_string(&mut p, &self.app_version, MAX_TEXT_LEN)?;
        put_string(&mut p, &self.device_model, MAX_TEXT_LEN)?;
        if let Some(f) = &self.features {
            p.extend_from_slice(&f.capabilities.to_le_bytes());
            f.adb_bridge.put(&mut p)?;
        }
        Ok(p)
    }

    pub fn decode(buf: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(buf);
        let protocol_version = r.u8()?;
        let sdk_int = r.u32()?;
        let app_version = r.string(MAX_TEXT_LEN)?;
        let device_model = r.string(MAX_TEXT_LEN)?;
        // No tail: a phone from before capabilities. Otherwise the tail is exactly one block.
        let features = if r.rest_len() == 0 {
            None
        } else {
            let capabilities = r.u32()?;
            let adb_bridge = crate::adb_bridge::AdbBridgeStatus::read(&mut r)?;
            Some(PeerFeatures { capabilities, adb_bridge })
        };
        r.finish_lenient();
        Ok(Self { protocol_version, sdk_int, app_version, device_model, features })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Task 8: owned decoders return the same values as the borrowing ones and reject the same
    /// frames.
    #[test]
    fn owned_decoders_match_borrowed() {
        let req = RpcRequest { id: 9, method: "vfs.write".into(), body: vec![5; 1000] };
        let f = req.to_frame().unwrap();
        assert_eq!(RpcRequest::from_frame_owned(f.clone()).unwrap(), RpcRequest::from_frame(&f).unwrap());
        let resp = RpcResponse { id: 3, status: STATUS_OK, body: vec![7; 4096] };
        let rf = resp.to_frame();
        assert_eq!(RpcResponse::from_frame_owned(rf.clone()).unwrap(), resp);
        let push = Push { topic: "notif.posted".into(), body: vec![1, 2, 3] };
        let pf = push.to_frame().unwrap();
        assert_eq!(Push::from_frame_owned(pf.clone()).unwrap(), push);
        assert!(RpcResponse::from_frame_owned(pf.clone()).is_err());
        assert!(Push::from_frame_owned(rf.clone()).is_err());
        assert!(RpcRequest::from_frame_owned(rf).is_err());
        let short = Frame::new(FrameKind::RpcResponse, 1, vec![1]);
        assert!(RpcResponse::from_frame_owned(short).is_err());
        let empty_body = RpcResponse { id: 4, status: 404, body: Vec::new() };
        assert_eq!(RpcResponse::from_frame_owned(empty_body.to_frame()).unwrap(), empty_body);
    }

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
            features: None,
        };
        let bytes = info.encode().unwrap();
        assert_eq!(
            bytes,
            [1, 35, 0, 0, 0, 5, 0, b'0', b'.', b'1', b'.', b'0', 5, 0, b'V', b'2', b'4', b'0', b'1']
        );
        assert_eq!(HelloInfo::decode(&bytes).unwrap(), info);
    }

    /// Same vector the Kotlin `ProtocolCodecTest.helloWithFeaturesMatchesRustGolden` test checks.
    #[test]
    fn hello_with_features_golden() {
        use crate::adb_bridge::AdbBridgeStatus;
        let info = HelloInfo {
            protocol_version: 3,
            sdk_int: 36,
            app_version: "0.1.0".into(),
            device_model: "V2437".into(),
            features: Some(PeerFeatures {
                capabilities: CAP_SESSION_ROLES | CAP_ADB_BRIDGE,
                adb_bridge: AdbBridgeStatus { enabled: true, armed_port: Some(64946) },
            }),
        };
        let bytes = info.encode().unwrap();
        let golden = include_str!("../testdata/hello_features.hex").trim();
        assert_eq!(crate::ecdh::hex_lower(&bytes), golden);
        assert_eq!(HelloInfo::decode(&bytes).unwrap(), info);
        let f = info.features.unwrap();
        assert!(f.supports_adb_bridge());
        assert!(f.adb_bridge.has_armed_port());
    }

    #[test]
    fn hello_from_an_older_phone_has_no_features() {
        let old = [1u8, 35, 0, 0, 0, 1, 0, b'1', 1, 0, b'M'];
        let info = HelloInfo::decode(&old).unwrap();
        assert_eq!(info.features, None);
    }

    #[test]
    fn unknown_capability_bits_are_kept_and_ignored() {
        let info = HelloInfo {
            protocol_version: 3,
            sdk_int: 36,
            app_version: "x".into(),
            device_model: "y".into(),
            features: Some(PeerFeatures { capabilities: 0x8000_0001, adb_bridge: Default::default() }),
        };
        let back = HelloInfo::decode(&info.encode().unwrap()).unwrap();
        let f = back.features.unwrap();
        assert_eq!(f.capabilities, 0x8000_0001);
        assert!(!f.supports_adb_bridge(), "the bridge bit alone is required too");
    }

    #[test]
    fn bridge_support_needs_both_capability_bits() {
        let bridge_only = PeerFeatures { capabilities: CAP_ADB_BRIDGE, adb_bridge: Default::default() };
        assert!(!bridge_only.supports_adb_bridge());
    }

    #[test]
    fn partial_or_invalid_feature_tail_is_rejected() {
        let mut bytes = HelloInfo {
            protocol_version: 3,
            sdk_int: 36,
            app_version: "x".into(),
            device_model: "y".into(),
            features: None,
        }
        .encode()
        .unwrap();
        let base = bytes.clone();
        // A truncated capability word.
        bytes.extend_from_slice(&[3, 0]);
        assert!(HelloInfo::decode(&bytes).is_err());
        // An armed port while disabled.
        let mut bad = base.clone();
        bad.extend_from_slice(&3u32.to_le_bytes());
        bad.extend_from_slice(&[0, 0x50, 0xC3]);
        assert!(HelloInfo::decode(&bad).is_err());
        // F-48 / R-16: extra bytes after a complete tail are a newer phone's additions.
        let mut long = base;
        long.extend_from_slice(&3u32.to_le_bytes());
        long.extend_from_slice(&[1, 0, 0, 9]);
        let info = HelloInfo::decode(&long).expect("longer tail");
        assert_eq!(info.features.map(|f| f.capabilities), Some(3));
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
