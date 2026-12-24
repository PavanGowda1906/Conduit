//! The phone-to-computer wire format: codec ids, 12-byte headers, and messages on the control socket.
//! Pure parsing plus two small async readers; policy (queues, dropping) lives elsewhere.

use tokio::io::{AsyncRead, AsyncReadExt};
use zeroize::Zeroizing;

pub(crate) const HEADER_BYTES: usize = 12;
/// Largest frame accepted. A 4K key frame at the highest bit rate stays far below this.
pub(crate) const MAX_PACKET_BYTES: u32 = 32 * 1024 * 1024;
/// Largest clipboard text the server sends.
const MAX_CLIPBOARD_BYTES: u32 = 1 << 18;

const FLAG_SESSION: u64 = 1 << 63;
const FLAG_CONFIG: u64 = 1 << 62;
const FLAG_KEY: u64 = 1 << 61;
const PTS_MASK: u64 = FLAG_KEY - 1;

/// Video codec of the running stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoCodec {
    H264,
    H265,
}

impl VideoCodec {
    fn from_id(id: u32) -> Option<VideoCodec> {
        match &id.to_be_bytes() {
            b"h264" => Some(VideoCodec::H264),
            b"h265" => Some(VideoCodec::H265),
            _ => None,
        }
    }
}

/// Audio codec of the running stream. Always 48 kHz stereo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioCodec {
    /// One Opus packet per [`AudioPacket`]; the config packet is an `OpusHead` block.
    Opus,
    /// Interleaved signed 16-bit little-endian samples, 4 bytes per frame.
    RawS16Le,
}

impl AudioCodec {
    pub const SAMPLE_RATE: u32 = 48_000;
    pub const CHANNELS: u32 = 2;

    fn from_id(id: u32) -> Option<AudioCodec> {
        match &id.to_be_bytes() {
            b"opus" => Some(AudioCodec::Opus),
            b"\0raw" => Some(AudioCodec::RawS16Le),
            _ => None,
        }
    }
}

/// The picture's size, sent when the stream starts and whenever the phone rotates, folds or resizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoSize {
    pub width: u32,
    pub height: u32,
    /// The change answers our own resize request (flexible virtual display), not something on the phone.
    pub client_resized: bool,
}

/// One encoded video packet in Annex B form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPacket {
    pub data: Vec<u8>,
    /// Presentation time in microseconds; `None` for a config packet.
    pub pts_us: Option<u64>,
    /// Codec configuration (SPS, PPS, VPS) for the frames that follow, not a picture. Decoders that want it
    /// glued to the key frame can use [`crate::ConfigMerger`].
    pub config: bool,
    pub keyframe: bool,
    /// Packets were dropped before this one because the consumer fell behind: flush the decoder first.
    pub discontinuity: bool,
}

/// One encoded audio packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPacket {
    pub data: Vec<u8>,
    pub pts_us: Option<u64>,
    pub config: bool,
    /// Older packets were dropped because the consumer fell behind.
    pub discontinuity: bool,
}

/// First word of a stream.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StreamStart<C> {
    Codec(C),
    /// The phone can't provide this stream (audio before Android 11, capture refused). Not an error.
    Disabled,
    /// The server could not configure the encoder and is about to exit.
    Failed,
    Unknown,
}

fn stream_start<C>(id: u32, codec: Option<C>) -> StreamStart<C> {
    match (id, codec) {
        (0, _) => StreamStart::Disabled,
        (1, _) => StreamStart::Failed,
        (_, Some(c)) => StreamStart::Codec(c),
        (_, None) => StreamStart::Unknown,
    }
}

pub(crate) fn video_start(id: u32) -> StreamStart<VideoCodec> {
    stream_start(id, VideoCodec::from_id(id))
}

pub(crate) fn audio_start(id: u32) -> StreamStart<AudioCodec> {
    stream_start(id, AudioCodec::from_id(id))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Header {
    Session(VideoSize),
    Media { pts_us: Option<u64>, config: bool, keyframe: bool, len: u32 },
}

pub(crate) fn parse_header(h: &[u8; HEADER_BYTES]) -> Result<Header, &'static str> {
    let word = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    let first = (u64::from(word(0)) << 32) | u64::from(word(4));
    if first & FLAG_SESSION != 0 {
        let size = VideoSize { width: word(4), height: word(8), client_resized: word(0) & 1 != 0 };
        // Event coordinates are 16-bit, so no usable picture is larger.
        let side = 1..=u32::from(u16::MAX);
        if !side.contains(&size.width) || !side.contains(&size.height) {
            return Err("impossible picture size");
        }
        return Ok(Header::Session(size));
    }
    let len = word(8);
    if len == 0 || len > MAX_PACKET_BYTES {
        return Err("impossible packet size");
    }
    let config = first & FLAG_CONFIG != 0;
    Ok(Header::Media {
        pts_us: (!config).then_some(first & PTS_MASK),
        config,
        keyframe: first & FLAG_KEY != 0,
        len,
    })
}

/// `None` at a clean end of stream before the header's first byte or anywhere inside it.
pub(crate) async fn read_header<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Option<[u8; HEADER_BYTES]>> {
    let mut h = [0u8; HEADER_BYTES];
    match r.read_exact(&mut h).await {
        Ok(_) => Ok(Some(h)),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(None),
        Err(e) => Err(e),
    }
}

pub(crate) async fn read_payload<R: AsyncRead + Unpin>(r: &mut R, len: u32) -> std::io::Result<Vec<u8>> {
    let len = len as usize;
    // Grows with the data that really arrives instead of trusting the header with one huge allocation.
    let mut data = Vec::with_capacity(len.min(1 << 20));
    let got = r.take(len as u64).read_to_end(&mut data).await?;
    if got < len {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(data)
}

/// Phone-to-computer messages on the control socket.
pub(crate) enum DeviceMessage {
    Clipboard(Zeroizing<String>),
    ClipboardAck(u64),
    UhidOutput { id: u16, data: Vec<u8> },
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum DeviceMessageError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Protocol(&'static str),
}

pub(crate) async fn read_device_message<R: AsyncRead + Unpin>(r: &mut R) -> Result<DeviceMessage, DeviceMessageError> {
    match r.read_u8().await? {
        0 => {
            let len = r.read_u32().await?;
            if len > MAX_CLIPBOARD_BYTES {
                return Err(DeviceMessageError::Protocol("clipboard message too large"));
            }
            let mut raw = Zeroizing::new(vec![0u8; len as usize]);
            r.read_exact(&mut raw).await?;
            Ok(DeviceMessage::Clipboard(Zeroizing::new(String::from_utf8_lossy(&raw).into_owned())))
        }
        1 => Ok(DeviceMessage::ClipboardAck(r.read_u64().await?)),
        2 => {
            let id = r.read_u16().await?;
            let len = r.read_u16().await?;
            let mut data = vec![0u8; usize::from(len)];
            r.read_exact(&mut data).await?;
            Ok(DeviceMessage::UhidOutput { id, data })
        }
        _ => Err(DeviceMessageError::Protocol("unknown message from the phone")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_ids() {
        assert_eq!(video_start(0x6832_3634), StreamStart::Codec(VideoCodec::H264));
        assert_eq!(video_start(0x6832_3635), StreamStart::Codec(VideoCodec::H265));
        assert_eq!(video_start(0x0061_7631), StreamStart::Unknown);
        assert_eq!(video_start(1), StreamStart::Failed);
        assert_eq!(audio_start(0x6f70_7573), StreamStart::Codec(AudioCodec::Opus));
        assert_eq!(audio_start(0x0072_6177), StreamStart::Codec(AudioCodec::RawS16Le));
        assert_eq!(audio_start(0), StreamStart::Disabled);
    }

    #[test]
    fn session_header() {
        let h = [0x80, 0, 0, 0, 0, 0, 4, 0x38, 0, 0, 9, 0x60];
        let size = VideoSize { width: 1080, height: 2400, client_resized: false };
        assert_eq!(parse_header(&h), Ok(Header::Session(size)));
        let h = [0x80, 0, 0, 1, 0, 0, 4, 0x38, 0, 0, 9, 0x60];
        assert_eq!(parse_header(&h), Ok(Header::Session(VideoSize { client_resized: true, ..size })));
        assert!(parse_header(&[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9, 0x60]).is_err());
        assert!(parse_header(&[0x80, 0, 0, 0, 0, 1, 0, 0, 0, 0, 9, 0x60]).is_err());
    }

    #[test]
    fn media_header() {
        let config = [0x40, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 30];
        assert_eq!(
            parse_header(&config),
            Ok(Header::Media { pts_us: None, config: true, keyframe: false, len: 30 })
        );
        let key = [0x20, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0];
        assert_eq!(
            parse_header(&key),
            Ok(Header::Media { pts_us: Some(65_536), config: false, keyframe: true, len: 256 })
        );
        let plain = [0x1f, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 1];
        assert_eq!(
            parse_header(&plain),
            Ok(Header::Media { pts_us: Some((1 << 61) - 1), config: false, keyframe: false, len: 1 })
        );
        assert!(parse_header(&[0; 12]).is_err());
        assert!(parse_header(&[0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0, 0, 0]).is_err());
    }

    #[tokio::test]
    async fn payload_must_be_complete() {
        assert_eq!(read_payload(&mut &b"abcd"[..], 3).await.unwrap(), b"abc");
        assert!(read_payload(&mut &b"ab"[..], 3).await.is_err());
        assert_eq!(read_header(&mut &b"short"[..]).await.unwrap(), None);
    }

    #[tokio::test]
    async fn device_messages() {
        let mut wire = &b"\x00\x00\x00\x00\x02hi\x01\x00\x00\x00\x00\x00\x00\x01\x02\x02\x00\x01\x00\x01\x02\x09"[..];
        assert!(matches!(read_device_message(&mut wire).await, Ok(DeviceMessage::Clipboard(t)) if *t == "hi"));
        assert!(matches!(read_device_message(&mut wire).await, Ok(DeviceMessage::ClipboardAck(0x102))));
        assert!(
            matches!(read_device_message(&mut wire).await, Ok(DeviceMessage::UhidOutput { id: 1, data }) if data == [2])
        );
        assert!(matches!(read_device_message(&mut wire).await, Err(DeviceMessageError::Protocol(_))));
        let mut huge = &b"\x00\x7f\xff\xff\xff"[..];
        assert!(matches!(read_device_message(&mut huge).await, Err(DeviceMessageError::Protocol(_))));
    }
}
