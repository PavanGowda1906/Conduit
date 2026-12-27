//! The one video path for everything Conduit shows inside its window: the wireless mirror and
//! camera, and any other H.264 / H.265 stream from the phone. Plus [`audio::Player`] for phone sound.
//!
//! ```text
//! any thread            GStreamer streaming thread                    GTK main thread
//! Input::push -> Gate -> appsrc ! parse ! decoder [! GPU convert] ! gtk4paintablesink -> Screen
//! ```
//!
//! | File | Contents | Needs |
//! |---|---|---|
//! | `sps.rs` | rewrites the H.264 SPS so decoders output every picture at once | nothing (unit-tested) |
//! | `bitstream.rs` | parameter sets, keyframe recovery ([`bitstream::Gate`]) | nothing (unit-tested) |
//! | `meter.rs` | live numbers ([`Stats`]) | nothing (unit-tested) |
//! | `decoders.rs` | which decoder: a one-time test decode, the display's GPU first | GStreamer |
//! | `pipeline.rs` | [`Pipeline`] and [`Input`] | GStreamer, GTK |
//! | `screen.rs` | [`Screen`], the paintable a `gtk::Picture` shows | GTK |
//! | `audio.rs` | [`audio::Player`] | GStreamer |
//! | `desktop_feed.rs` | this computer's own screen as pictures, for Remote PC | GStreamer |
//!
//! On the hardware path a picture never touches the CPU: the decoder's buffer (a dmabuf, or a GL
//! texture on NVIDIA) is what GTK draws, and the GPU converts colours, scales and rotates it.
//! Without `gtk4paintablesink` pictures go through a memory texture. Only the newest picture is
//! ever shown; nothing waits for a clock.
//!
//! Debugging: `CONDUIT_VIDEO_DECODER=software|<GStreamer element>` picks the decoder and
//! `CONDUIT_VIDEO_SINK=memory` turns the GPU presentation off.
//!
//! Privacy: stream bytes and pictures are never logged or written anywhere.

// Parts of this API are for the mirror, PC Mode and camera views, which adopt it separately.
#![allow(dead_code)]

pub mod audio;
pub mod bitstream;
pub mod desktop_feed;
mod meter;
mod screen;
pub mod sps;
pub mod webcam;

#[cfg(feature = "wireless-video")]
mod decoders;
#[cfg(feature = "wireless-video")]
mod pipeline;
#[cfg(not(feature = "wireless-video"))]
#[path = "pipeline_stub.rs"]
mod pipeline;

#[cfg(all(test, feature = "wireless-video"))]
mod bench;
#[cfg(all(test, feature = "wireless-video"))]
mod soak;
#[cfg(all(test, feature = "wireless-video"))]
mod live;

pub use meter::Stats;
#[allow(unused_imports)] // `prewarm` is for whoever knows a stream is coming
pub use pipeline::{prewarm, stop_all, Input, Pipeline};
pub use screen::Screen;

pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    H265,
}

/// One encoded picture (or a unit with only parameter sets) in Annex-B form.
#[derive(Clone)]
pub struct AccessUnit {
    pub data: Vec<u8>,
    /// The phone's capture time. Not used for display timing (live video shows at once).
    pub pts_us: u64,
    /// The sender marked it a keyframe (also detected from the data).
    pub keyframe: bool,
    /// Carries parameter sets (also detected from the data).
    pub config: bool,
    /// Clockwise degrees (0, 90, 180, 270) that turn the decoded picture upright.
    pub rotation: u16,
}

impl std::fmt::Debug for AccessUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessUnit")
            .field("len", &self.data.len())
            .field("keyframe", &self.keyframe)
            .field("rotation", &self.rotation)
            .finish_non_exhaustive()
    }
}

/// Decoded size (before rotation) and the clockwise rotation applied for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub rotation: u16,
}

impl VideoFormat {
    /// The size on screen, rotation applied.
    pub fn upright(&self) -> (u32, u32) {
        if self.rotation % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

/// Pipeline -> owner, on the main thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The first picture of a stream is about to show, or the size or rotation changed.
    Format(VideoFormat),
    /// Decoding waits for a keyframe: ask the phone for one (at most one event per 300 ms).
    NeedKeyframe,
    /// A decoder took over (also after a fallback from hardware to software).
    Decoder { name: String, hardware: bool },
    /// Nothing on this computer can decode the stream. The text is ready to show.
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DecoderChoice {
    /// The best one that passes its test decode.
    #[default]
    Auto,
    Software,
    /// One GStreamer element, e.g. `vah264dec`.
    Element(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Options {
    pub decoder: DecoderChoice,
    /// Show pictures from main memory instead of GPU buffers.
    pub memory_only: bool,
}

impl Options {
    /// The defaults with the debugging variables applied.
    pub fn from_env() -> Options {
        Options::parse(
            std::env::var("CONDUIT_VIDEO_DECODER").ok().as_deref(),
            std::env::var("CONDUIT_VIDEO_SINK").ok().as_deref(),
        )
    }

    fn parse(decoder: Option<&str>, sink: Option<&str>) -> Options {
        Options {
            decoder: match decoder.map(str::trim) {
                None | Some("" | "auto") => DecoderChoice::Auto,
                Some("software") => DecoderChoice::Software,
                Some(e) => DecoderChoice::Element(e.to_owned()),
            },
            memory_only: sink.map(str::trim) == Some("memory"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_from_the_environment() {
        assert_eq!(Options::parse(None, None), Options::default());
        assert_eq!(Options::parse(Some("auto"), Some("gpu")), Options::default());
        let o = Options::parse(Some(" software "), Some("memory"));
        assert_eq!((o.decoder, o.memory_only), (DecoderChoice::Software, true));
        assert_eq!(Options::parse(Some("vah264dec"), None).decoder, DecoderChoice::Element("vah264dec".into()));
    }

    #[test]
    fn upright_size_and_redacted_debug() {
        let f = VideoFormat { width: 1920, height: 1080, rotation: 90 };
        assert_eq!(f.upright(), (1080, 1920));
        assert_eq!(VideoFormat { rotation: 180, ..f }.upright(), (1920, 1080));
        let au = AccessUnit { data: vec![0xAB, 0xCD], pts_us: 1, keyframe: true, config: false, rotation: 0 };
        let dbg = format!("{au:?}");
        assert!(dbg.contains("len: 2") && !dbg.contains("171"), "{dbg}");
    }
}
