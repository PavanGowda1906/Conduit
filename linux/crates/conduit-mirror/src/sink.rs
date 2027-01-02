//! The consumer side of a session.

use conduit_scrcpy::output::VirtualDisplayInfo;
use zeroize::Zeroizing;

use crate::demux::{AudioCodec, AudioPacket, VideoCodec, VideoPacket, VideoSize};
use crate::error::EndReason;

/// Receives everything a session produces. Shared between threads, so implementations use interior
/// mutability; none of the calls happen on the caller's (GTK) thread.
///
/// - `video_*` calls come in order from one dedicated thread. Decode right there: the engine keeps reading
///   the socket meanwhile, and when the callbacks fall behind it skips to a fresh key frame instead of
///   letting delay build up.
/// - `audio_*` calls come in order from a second dedicated thread, with the same rule (old packets go first).
/// - The remaining calls come from the async runtime and must return quickly.
/// - `ended` is the last call and comes exactly once for every session `connect` returned.
pub trait MirrorSink: Send + Sync + 'static {
    /// The stream's codec, once, before anything else about video.
    fn video_codec(&self, codec: VideoCodec);
    /// The picture has this size from the next packet on. Pointer events must carry it.
    fn video_size(&self, size: VideoSize);
    fn video_packet(&self, packet: VideoPacket);

    fn audio_codec(&self, _codec: AudioCodec) {}
    fn audio_packet(&self, _packet: AudioPacket) {}
    /// Audio was asked for but this phone can't provide it. Video goes on.
    fn audio_unavailable(&self) {}

    /// The virtual display exists. Only for [`crate::VideoSource::NewDisplay`].
    fn display(&self, _info: VirtualDisplayInfo) {}
    /// The server switched the phone's own panel, because it was asked to or by itself.
    fn panel(&self, _on: bool) {}
    /// The phone takes no clicks and keys from this session ([`conduit_scrcpy::output::INPUT_REFUSED`]). Once.
    fn input_refused(&self) {}
    /// The phone's clipboard changed (or was asked for). Never log it.
    fn clipboard(&self, _text: Zeroizing<String>) {}
    /// The phone applied the clipboard sent with this sequence number.
    fn clipboard_ack(&self, _sequence: u64) {}
    /// Keyboard lights and the like for a UHID device: Caps Lock is bit 1 of the first byte.
    fn uhid_output(&self, _id: u16, _data: &[u8]) {}

    fn ended(&self, reason: EndReason);
}
