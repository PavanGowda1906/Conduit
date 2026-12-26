//! Live phone sound: Opus packets or raw PCM to the default output, with a small delay that stays
//! put.
//!
//! The phone's clock and the sound card's never agree exactly, so without a limit the delay would
//! creep up over a long session. The queue in front of the device holds at most [`QUEUE_MS`]; when
//! it is full the oldest samples go. An empty queue plays silence.
//!
//! Sound is never logged or stored.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// One Opus packet per push (no Ogg).
    Opus { channels: u8 },
    /// Interleaved signed 16-bit little-endian samples.
    S16 { rate: u32, channels: u8 },
}

/// Decoded sound waiting for the device, at most.
pub const QUEUE_MS: u64 = 60;
/// The device buffer.
pub const DEVICE_MS: u64 = 40;
/// [`QUEUE_MS`] for sound without a picture, where an even flow matters more than the delay (the Mac's
/// `--audio-buffer=200`).
pub const STEADY_QUEUE_MS: u64 = 200;
/// Silence in front of such a stream: what the link may be late by before it is heard.
#[cfg(feature = "wireless-video")]
const CUSHION_MS: u64 = 120;

/// Slider position (0..=1) to gain: cubic, like the desktop's own volume control.
fn gain(volume: f64) -> f64 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0).powi(3)
    } else {
        1.0
    }
}

#[cfg(feature = "wireless-video")]
mod imp {
    use super::{gain, Format, CUSHION_MS, DEVICE_MS, QUEUE_MS, STEADY_QUEUE_MS};
    use gst::prelude::*;
    use gstreamer as gst;
    use gstreamer_app as gst_app;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// Plays one live sound stream. Dropping it stops the sound.
    pub struct Player {
        pipeline: gst::Pipeline,
        input: Input,
        volume: gst::Element,
        failed: Arc<AtomicBool>,
    }

    /// The feeding end: any thread, never blocks.
    #[derive(Clone)]
    pub struct Input(gst_app::AppSrc);

    impl Input {
        /// One Opus packet, or any whole number of PCM frames.
        pub fn push(&self, data: Vec<u8>) {
            // Compressed input only piles up when the output is gone; then it is worthless.
            if !data.is_empty() && self.0.current_level_bytes() < 64 * 1024 {
                let _ = self.0.push_buffer(gst::Buffer::from_mut_slice(data));
            }
        }
    }

    fn make(name: &str) -> Result<gst::Element, String> {
        gst::ElementFactory::make(name)
            .build()
            .map_err(|_| format!("Phone sound needs the GStreamer element {name} (gst-plugins-base / gst-plugins-good)"))
    }

    fn microseconds(ms: u64) -> i64 {
        i64::try_from(ms * 1000).unwrap_or(40_000)
    }

    /// The sound server directly when its element is there (its buffer can be set), else whatever
    /// GStreamer finds.
    fn output() -> Result<gst::Element, String> {
        let Ok(sink) = make("pulsesink") else { return make("autoaudiosink") };
        sink.set_property("buffer-time", microseconds(DEVICE_MS));
        sink.set_property("latency-time", microseconds(DEVICE_MS / 4));
        Ok(sink)
    }

    impl Player {
        pub fn new(format: Format) -> Result<Player, String> {
            gst::init().map_err(|_| "GStreamer could not start".to_owned())?;
            Player::with_output(format, output()?, QUEUE_MS)
        }

        /// For sound alone: later, and without the gaps of an uneven link.
        pub fn steady(format: Format) -> Result<Player, String> {
            gst::init().map_err(|_| "GStreamer could not start".to_owned())?;
            let p = Player::with_output(format, output()?, STEADY_QUEUE_MS)?;
            if let Format::S16 { rate, channels } = format {
                let frames = u64::from(rate) * CUSHION_MS / 1000;
                p.input.push(vec![0; usize::try_from(frames).unwrap_or(0) * usize::from(channels) * 2]);
            }
            Ok(p)
        }

        pub(super) fn with_output(format: Format, sink: gst::Element, queue_ms: u64) -> Result<Player, String> {
            let caps = match format {
                Format::Opus { channels } => gst::Caps::builder("audio/x-opus")
                    .field("rate", 48_000i32)
                    .field("channels", i32::from(channels))
                    .field("channel-mapping-family", 0i32)
                    .build(),
                Format::S16 { rate, channels } => gst::Caps::builder("audio/x-raw")
                    .field("format", "S16LE")
                    .field("layout", "interleaved")
                    .field("rate", i32::try_from(rate).map_err(|_| "Unknown sound format")?)
                    .field("channels", i32::from(channels))
                    .build(),
            };
            let src = gst_app::AppSrc::builder()
                .caps(&caps)
                .format(gst::Format::Time)
                .is_live(true)
                .do_timestamp(true)
                .block(false)
                .build();
            let mut chain = vec![src.clone().upcast::<gst::Element>()];
            if matches!(format, Format::Opus { .. }) {
                chain.push(make("opusdec")?);
            }
            let queue = make("queue")?;
            queue.set_property("max-size-buffers", 0u32);
            queue.set_property("max-size-bytes", 0u32);
            queue.set_property("max-size-time", queue_ms * 1_000_000);
            queue.set_property_from_str("leaky", "downstream");
            let volume = make("volume")?;
            // The device's own clock paces playback; the timestamps only say what came when.
            for (name, value) in [("sync", false), ("async", false)] {
                if sink.find_property(name).is_some() {
                    sink.set_property(name, value);
                }
            }
            chain.extend([queue, make("audioconvert")?, make("audioresample")?, volume.clone(), sink]);
            let pipeline = gst::Pipeline::new();
            pipeline.add_many(&chain).map_err(|_| "Phone sound could not start".to_owned())?;
            gst::Element::link_many(&chain).map_err(|_| "Phone sound could not start".to_owned())?;
            let failed = Arc::new(AtomicBool::new(false));
            if let Some(bus) = pipeline.bus() {
                let failed = Arc::clone(&failed);
                bus.set_sync_handler(move |_, msg| {
                    if let gst::MessageView::Error(_) = msg.view() {
                        failed.store(true, Ordering::Relaxed);
                    }
                    gst::BusSyncReply::Drop
                });
            }
            pipeline.set_state(gst::State::Playing).map_err(|_| {
                let _ = pipeline.set_state(gst::State::Null);
                "The sound output could not be opened".to_owned()
            })?;
            Ok(Player { pipeline, input: Input(src), volume, failed })
        }

        pub fn input(&self) -> Input {
            self.input.clone()
        }

        pub fn set_muted(&self, muted: bool) {
            self.volume.set_property("mute", muted);
        }

        pub fn is_muted(&self) -> bool {
            self.volume.property("mute")
        }

        /// 0.0 (silent) to 1.0 (as loud as the phone sends it), on a perceptual scale.
        pub fn set_volume(&self, volume: f64) {
            self.volume.set_property("volume", gain(volume));
        }

        /// The output went away or the stream could not be decoded: make a new player.
        pub fn failed(&self) -> bool {
            self.failed.load(Ordering::Relaxed)
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(not(feature = "wireless-video"))]
mod imp {
    use super::Format;

    pub struct Player;

    #[derive(Clone)]
    pub struct Input;

    impl Input {
        pub fn push(&self, _data: Vec<u8>) {}
    }

    impl Player {
        pub fn new(_format: Format) -> Result<Player, String> {
            Err("This build has no phone sound (cargo feature \"wireless-video\")".to_owned())
        }

        pub fn steady(format: Format) -> Result<Player, String> {
            Player::new(format)
        }

        pub fn input(&self) -> Input {
            Input
        }

        pub fn set_muted(&self, _muted: bool) {}

        pub fn is_muted(&self) -> bool {
            false
        }

        pub fn set_volume(&self, _volume: f64) {}

        pub fn failed(&self) -> bool {
            true
        }
    }
}

#[allow(unused_imports)] // the scrcpy mirror's sound
pub use imp::{Input, Player};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_curve() {
        assert_eq!((gain(0.0), gain(1.0), gain(7.0), gain(-1.0)), (0.0, 1.0, 1.0, 0.0));
        assert!((gain(0.5) - 0.125).abs() < 1e-9);
        assert_eq!(gain(f64::NAN), 1.0);
    }

    /// Never touches a sound device: the output is a `fakesink`.
    #[cfg(feature = "wireless-video")]
    #[test]
    fn pcm_flows_and_volume_applies() {
        use gstreamer::prelude::*;
        use std::sync::{Arc, Mutex};
        if gstreamer::init().is_err() {
            return;
        }
        let Ok(sink) = gstreamer::ElementFactory::make("fakesink").build() else { return };
        let peak = Arc::new(Mutex::new((0u64, 0i16)));
        let seen = Arc::clone(&peak);
        sink.static_pad("sink").expect("pad").add_probe(gstreamer::PadProbeType::BUFFER, move |_, info| {
            if let Some(b) = info.buffer().and_then(|b| b.map_readable().ok()) {
                let mut s = seen.lock().expect("lock");
                s.0 += b.size() as u64;
                s.1 = b.as_slice().as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).max().unwrap_or(0);
            }
            gstreamer::PadProbeReturn::Ok
        });
        let p = match Player::with_output(Format::S16 { rate: 48_000, channels: 2 }, sink, QUEUE_MS) {
            Ok(p) => p,
            Err(why) => return eprintln!("skipped: {why}"),
        };
        p.set_volume(0.5);
        let frame: Vec<u8> = std::iter::repeat_n(16_000i16.to_le_bytes(), 960 * 2).flatten().collect();
        for _ in 0..10 {
            p.input().push(frame.clone());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        let (bytes, max) = *peak.lock().expect("lock");
        assert!(!p.failed());
        assert!(bytes >= frame.len() as u64 * 5, "{bytes}");
        assert!((1_900..=2_100).contains(&max), "{max}");
        p.set_muted(true);
        assert!(p.is_muted());
    }
}
