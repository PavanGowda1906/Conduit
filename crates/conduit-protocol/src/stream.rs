//! Lossless byte streams for the encrypted ADB bridge (Slice 8.1).
//!
//! An [`crate::auth::SessionRole::AdbBridge`] session carries nothing but
//! [`FrameKind::Stream`] frames, each sealed with the session's ChaCha20-Poly1305 key like every
//! other post-auth frame. One bridge session multiplexes several ADB connections; the frame
//! header's `stream_id` says which one. All integers are little-endian.
//!
//! ```text
//! STREAM frame payload   op u8 | body
//!   op 1 OPEN     (empty)      new connection, Mac -> phone only
//!   op 2 DATA     bytes        1..=MAX_STREAM_CHUNK opaque bytes, either direction
//!   op 3 CLOSE    reason u8    this half is finished
//!   op 4 CREDIT   bytes u32    receiver grants the peer that many more bytes to send
//! ```
//!
//! Unlike [`FrameKind::Media`](crate::FrameKind::Media), which drops the oldest frames under
//! pressure, ADB bytes must all arrive in order. Pacing therefore comes from credits: a sender
//! starts with [`INITIAL_STREAM_WINDOW`] bytes of permission and must stop reading its local
//! socket when the window is empty, which pushes backpressure onto `adb` or `scrcpy` where it
//! belongs instead of letting an unbounded queue grow inside Conduit.
//!
//! Bridge payloads carry ADB traffic, which includes keystrokes and file contents, so
//! [`StreamMessage`]'s `Debug` prints lengths only and never bytes.

use crate::error::ProtocolError;
use crate::frame::{Frame, FrameKind};
use crate::wire::Reader;
use std::fmt;

/// Largest `DATA` body. Keeps one frame well inside
/// [`MAX_PAYLOAD`](crate::frame::MAX_PAYLOAD) and matches the 64 KiB reads the bridge does.
pub const MAX_STREAM_CHUNK: usize = 64 * 1024;

/// Bytes a sender may transmit on a fresh stream before it needs fresh credit.
pub const INITIAL_STREAM_WINDOW: u32 = 512 * 1024;

/// `stream_id` is never zero: it is the bridge's connection id and zero is reserved.
pub const MIN_STREAM_ID: u32 = 1;

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOp {
    Open = 1,
    Data = 2,
    Close = 3,
    Credit = 4,
}

impl StreamOp {
    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            1 => Ok(Self::Open),
            2 => Ok(Self::Data),
            3 => Ok(Self::Close),
            4 => Ok(Self::Credit),
            other => Err(ProtocolError::InvalidStreamOp(other)),
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }
}

/// Why a stream half closed. Carried in `CLOSE` so the Mac can tell "the phone will not do this"
/// apart from "this connection ended", and fall back instead of retrying forever.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamCloseReason {
    /// The local socket reached end of file: the normal end of an ADB connection.
    Normal = 0,
    /// Wireless scrcpy is switched off on the phone.
    Disabled = 1,
    /// No ADB port has been armed on the phone yet (it needs the cable once after a reboot).
    NotArmed = 2,
    /// The phone could not reach `adbd` on its own loopback.
    ConnectFailed = 3,
    /// Too many bridge streams are already open.
    TooManyStreams = 4,
    /// The peer broke the stream contract (bad op, chunk or credit).
    ProtocolError = 5,
}

impl StreamCloseReason {
    pub fn from_code(code: u8) -> Result<Self, ProtocolError> {
        match code {
            0 => Ok(Self::Normal),
            1 => Ok(Self::Disabled),
            2 => Ok(Self::NotArmed),
            3 => Ok(Self::ConnectFailed),
            4 => Ok(Self::TooManyStreams),
            5 => Ok(Self::ProtocolError),
            _ => Err(ProtocolError::Malformed("invalid stream close reason")),
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    /// True when retrying is pointless until the user does something (arm the port, flip the
    /// switch), so the Mac should fall back rather than reconnect.
    pub fn is_permanent(self) -> bool {
        matches!(self, Self::Disabled | Self::NotArmed)
    }
}

/// One message on a bridge stream.
#[derive(Clone, PartialEq, Eq)]
pub enum StreamMessage {
    Open,
    Data(Vec<u8>),
    Close(StreamCloseReason),
    Credit(u32),
}

impl fmt::Debug for StreamMessage {
    /// Never prints stream bytes: they are ADB traffic (keystrokes, file contents).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Data(b) => f.debug_struct("Data").field("len", &b.len()).finish(),
            Self::Close(r) => f.debug_tuple("Close").field(r).finish(),
            Self::Credit(n) => f.debug_tuple("Credit").field(n).finish(),
        }
    }
}

impl StreamMessage {
    pub fn op(&self) -> StreamOp {
        match self {
            Self::Open => StreamOp::Open,
            Self::Data(_) => StreamOp::Data,
            Self::Close(_) => StreamOp::Close,
            Self::Credit(_) => StreamOp::Credit,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = Vec::with_capacity(match self {
            Self::Data(b) => 1 + b.len(),
            Self::Credit(_) => 5,
            _ => 2,
        });
        out.push(self.op().code());
        match self {
            Self::Open => {}
            Self::Data(b) => {
                if b.is_empty() {
                    return Err(ProtocolError::Malformed("empty stream chunk"));
                }
                if b.len() > MAX_STREAM_CHUNK {
                    return Err(ProtocolError::Malformed("stream chunk too large"));
                }
                out.extend_from_slice(b);
            }
            Self::Close(reason) => out.push(reason.code()),
            Self::Credit(n) => {
                if *n == 0 || *n > INITIAL_STREAM_WINDOW {
                    return Err(ProtocolError::Malformed("invalid stream credit"));
                }
                out.extend_from_slice(&n.to_le_bytes());
            }
        }
        Ok(out)
    }

    pub fn decode(payload: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(payload);
        let op = StreamOp::from_code(r.u8()?)?;
        match op {
            StreamOp::Open => {
                r.finish()?;
                Ok(Self::Open)
            }
            StreamOp::Data => {
                let body = r.rest();
                if body.is_empty() {
                    return Err(ProtocolError::Malformed("empty stream chunk"));
                }
                if body.len() > MAX_STREAM_CHUNK {
                    return Err(ProtocolError::Malformed("stream chunk too large"));
                }
                Ok(Self::Data(body.to_vec()))
            }
            StreamOp::Close => {
                let reason = StreamCloseReason::from_code(r.u8()?)?;
                r.finish()?;
                Ok(Self::Close(reason))
            }
            StreamOp::Credit => {
                let n = r.u32()?;
                r.finish()?;
                if n == 0 || n > INITIAL_STREAM_WINDOW {
                    return Err(ProtocolError::Malformed("invalid stream credit"));
                }
                Ok(Self::Credit(n))
            }
        }
    }

    pub fn to_frame(&self, stream_id: u32) -> Result<Frame, ProtocolError> {
        if stream_id < MIN_STREAM_ID {
            return Err(ProtocolError::Malformed("empty bridge stream id"));
        }
        Ok(Frame::new(FrameKind::Stream, stream_id, self.encode()?))
    }

    /// Returns the connection id and the message.
    pub fn from_frame(frame: &Frame) -> Result<(u32, Self), ProtocolError> {
        if frame.kind != FrameKind::Stream {
            return Err(ProtocolError::UnexpectedFrame);
        }
        if frame.stream_id < MIN_STREAM_ID {
            return Err(ProtocolError::Malformed("empty bridge stream id"));
        }
        Ok((frame.stream_id, Self::decode(&frame.payload)?))
    }

    /// Like [`Self::from_frame`], but a `Data` message keeps the frame's buffer (the op byte is
    /// moved out in place) instead of copying the chunk.
    pub fn from_frame_owned(frame: Frame) -> Result<(u32, Self), ProtocolError> {
        if frame.kind != FrameKind::Stream {
            return Err(ProtocolError::UnexpectedFrame);
        }
        if frame.stream_id < MIN_STREAM_ID {
            return Err(ProtocolError::Malformed("empty bridge stream id"));
        }
        let id = frame.stream_id;
        let mut payload = frame.payload;
        if payload.first().copied() == Some(StreamOp::Data.code()) {
            if payload.len() == 1 {
                return Err(ProtocolError::Malformed("empty stream chunk"));
            }
            if payload.len() - 1 > MAX_STREAM_CHUNK {
                return Err(ProtocolError::Malformed("stream chunk too large"));
            }
            payload.drain(..1);
            return Ok((id, Self::Data(payload)));
        }
        Ok((id, Self::decode(&payload)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecdh::hex_lower;

    fn round_trip(m: &StreamMessage) {
        let frame = m.to_frame(7).expect("frame");
        // Task 8: the owned decoder agrees with the borrowing one.
        assert_eq!(StreamMessage::from_frame_owned(frame.clone()), StreamMessage::from_frame(&frame));
        assert_eq!(frame.kind, FrameKind::Stream);
        assert_eq!(frame.stream_id, 7);
        let (id, back) = StreamMessage::from_frame(&frame).expect("decode");
        assert_eq!(id, 7);
        assert_eq!(&back, m);
    }

    #[test]
    fn every_op_round_trips() {
        round_trip(&StreamMessage::Open);
        round_trip(&StreamMessage::Data(vec![1, 2, 3, 4]));
        round_trip(&StreamMessage::Close(StreamCloseReason::Normal));
        round_trip(&StreamMessage::Close(StreamCloseReason::NotArmed));
        round_trip(&StreamMessage::Credit(64 * 1024));
    }

    #[test]
    fn max_chunk_is_accepted_and_one_more_byte_is_not() {
        round_trip(&StreamMessage::Data(vec![0xAB; MAX_STREAM_CHUNK]));
        assert_eq!(
            StreamMessage::Data(vec![0; MAX_STREAM_CHUNK + 1]).encode(),
            Err(ProtocolError::Malformed("stream chunk too large"))
        );
        let mut oversized = vec![StreamOp::Data.code()];
        oversized.extend_from_slice(&[0; MAX_STREAM_CHUNK + 1]);
        assert_eq!(
            StreamMessage::decode(&oversized),
            Err(ProtocolError::Malformed("stream chunk too large"))
        );
    }

    #[test]
    fn empty_data_is_rejected_so_eof_cannot_be_faked() {
        assert_eq!(
            StreamMessage::Data(Vec::new()).encode(),
            Err(ProtocolError::Malformed("empty stream chunk"))
        );
        assert_eq!(
            StreamMessage::decode(&[StreamOp::Data.code()]),
            Err(ProtocolError::Malformed("empty stream chunk"))
        );
    }

    #[test]
    fn credit_must_be_non_zero_and_within_the_window() {
        assert_eq!(
            StreamMessage::Credit(0).encode(),
            Err(ProtocolError::Malformed("invalid stream credit"))
        );
        assert_eq!(
            StreamMessage::Credit(INITIAL_STREAM_WINDOW + 1).encode(),
            Err(ProtocolError::Malformed("invalid stream credit"))
        );
        let mut too_big = vec![StreamOp::Credit.code()];
        too_big.extend_from_slice(&(INITIAL_STREAM_WINDOW + 1).to_le_bytes());
        assert_eq!(
            StreamMessage::decode(&too_big),
            Err(ProtocolError::Malformed("invalid stream credit"))
        );
    }

    #[test]
    fn unknown_op_and_zero_stream_id_are_rejected() {
        assert_eq!(StreamMessage::decode(&[0]), Err(ProtocolError::InvalidStreamOp(0)));
        assert_eq!(StreamMessage::decode(&[5]), Err(ProtocolError::InvalidStreamOp(5)));
        assert_eq!(
            StreamMessage::Open.to_frame(0),
            Err(ProtocolError::Malformed("empty bridge stream id"))
        );
        let zero = Frame::new(FrameKind::Stream, 0, vec![StreamOp::Open.code()]);
        assert_eq!(
            StreamMessage::from_frame(&zero),
            Err(ProtocolError::Malformed("empty bridge stream id"))
        );
    }

    #[test]
    fn trailing_bytes_and_wrong_kind_are_rejected() {
        assert_eq!(
            StreamMessage::decode(&[StreamOp::Open.code(), 0]),
            Err(ProtocolError::Malformed("trailing bytes"))
        );
        assert_eq!(
            StreamMessage::decode(&[StreamOp::Close.code(), 0, 9]),
            Err(ProtocolError::Malformed("trailing bytes"))
        );
        let media = Frame::new(FrameKind::Media, 1, vec![StreamOp::Open.code()]);
        assert_eq!(StreamMessage::from_frame(&media), Err(ProtocolError::UnexpectedFrame));
        assert_eq!(StreamMessage::from_frame_owned(media), Err(ProtocolError::UnexpectedFrame));
        let empty = Frame::new(FrameKind::Stream, 1, vec![StreamOp::Data.code()]);
        assert_eq!(StreamMessage::from_frame_owned(empty.clone()), StreamMessage::from_frame(&empty));
        let mut huge = vec![StreamOp::Data.code()];
        huge.resize(MAX_STREAM_CHUNK + 2, 0);
        let huge = Frame::new(FrameKind::Stream, 1, huge);
        assert_eq!(StreamMessage::from_frame_owned(huge.clone()), StreamMessage::from_frame(&huge));
        let zero = Frame::new(FrameKind::Stream, 0, vec![StreamOp::Data.code(), 1]);
        assert!(StreamMessage::from_frame_owned(zero).is_err());
    }

    #[test]
    fn invalid_close_reason_is_rejected() {
        assert_eq!(
            StreamMessage::decode(&[StreamOp::Close.code(), 6]),
            Err(ProtocolError::Malformed("invalid stream close reason"))
        );
    }

    #[test]
    fn permanent_reasons_stop_the_mac_from_retrying() {
        assert!(StreamCloseReason::Disabled.is_permanent());
        assert!(StreamCloseReason::NotArmed.is_permanent());
        assert!(!StreamCloseReason::Normal.is_permanent());
        assert!(!StreamCloseReason::ConnectFailed.is_permanent());
    }

    /// Stream bytes must never reach a log or a crash report.
    #[test]
    fn debug_redacts_stream_bytes() {
        let secret = b"password hunter2".to_vec();
        let text = format!("{:?}", StreamMessage::Data(secret));
        assert_eq!(text, "Data { len: 16 }");
        assert!(!text.contains("hunter2"));
    }

    /// Same vectors the Kotlin `StreamWireTest.golden_bytes` test checks.
    #[test]
    fn stream_golden_bytes() {
        let golden = include_str!("../testdata/stream_frames.hex").trim();
        let mut wire = Vec::new();
        for (id, m) in [
            (1u32, StreamMessage::Open),
            (1, StreamMessage::Data(vec![0xDE, 0xAD, 0xBE, 0xEF])),
            (1, StreamMessage::Credit(INITIAL_STREAM_WINDOW)),
            (2, StreamMessage::Close(StreamCloseReason::NotArmed)),
        ] {
            let frame = m.to_frame(id).expect("frame");
            wire.extend_from_slice(&frame.encode().expect("encode"));
        }
        assert_eq!(hex_lower(&wire), golden);
    }
}
