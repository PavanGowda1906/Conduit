//! The phone's camera as a webcam: decodes the stream that is on screen a second time and writes it to
//! a v4l2loopback device. It is a pipeline of its own, so nothing it does can hold up or break the
//! picture in the app; it only shares the encoded units.
//!
//! The size is fixed for the life of the feed, because the app that reads the webcam can't follow
//! another one: the camera is fitted into it, also after the phone turned.

use std::path::Path;

/// Pictures that may wait for the decoder before a feed skips to the next keyframe.
#[cfg(feature = "wireless-video")]
const MAX_WAITING: u64 = 8;

/// What is wrong, ready to show.
pub type Problem = &'static str;

#[cfg(any(test, feature = "wireless-video"))]
/// Drops units until the decoder can start, and puts the newest parameter sets in front.
#[derive(Default)]
struct Gate {
    running: bool,
    config: Option<Vec<u8>>,
}

#[cfg(any(test, feature = "wireless-video"))]
impl Gate {
    /// The data to decode, or `None` with whether a keyframe is needed.
    fn on_unit(&mut self, data: &[u8], keyframe: bool, config: bool, behind: bool) -> Result<Vec<u8>, bool> {
        if config && !keyframe {
            self.config = Some(data.to_vec());
            return Err(false);
        }
        if behind {
            self.running = false;
        }
        if keyframe {
            self.running = true;
            // Sets that are in the unit already do no harm twice.
            let mut out = self.config.clone().unwrap_or_default();
            out.extend_from_slice(data);
            return Ok(out);
        }
        if self.running { Ok(data.to_vec()) } else { Err(true) }
    }
}

#[cfg(feature = "wireless-video")]
mod feed {
    use super::super::pipeline::{element, track, tune};
    use super::super::{decoders, lock, Codec, DecoderChoice};
    use super::{Gate, Path, Problem, MAX_WAITING};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use std::sync::Mutex;

    struct State {
        gate: Gate,
        rotation: u16,
    }

    pub struct Webcam {
        pipeline: gst::Pipeline,
        src: gst_app::AppSrc,
        turn: gst::Element,
        state: Mutex<State>,
    }

    impl Webcam {
        /// Opens `device` and waits for pictures. `on_problem` runs on another thread, when the feed
        /// is broken for good. Blocks for a moment: not for the main thread.
        pub fn start(
            device: &Path,
            size: (u32, u32),
            on_problem: impl Fn(Problem) + Send + Sync + 'static,
        ) -> Result<Webcam, Problem> {
            gst::init().map_err(|_| "GStreamer could not start")?;
            let sink = element("v4l2sink").map_err(|_| "The webcam needs the GStreamer plugin v4l2 (gst-plugins-good)")?;
            sink.set_property("device", device.to_str().ok_or("This webcam device can't be used")?);
            Webcam::into_sink(sink, size, on_problem)
        }

        pub(super) fn into_sink(
            sink: gst::Element,
            size: (u32, u32),
            on_problem: impl Fn(Problem) + Send + Sync + 'static,
        ) -> Result<Webcam, Problem> {
            const PARTS: Problem = "The webcam needs the GStreamer base plugins";
            const DECODER: Problem = "Nothing here can decode the camera for the webcam";
            sink.set_property("sync", false);
            let choices = decoders::choose(Codec::H264, &DecoderChoice::Auto).map_err(|_| DECODER)?;
            // Into main memory, where the loopback device takes it from.
            let dec = choices.iter().find_map(|d| element(&d.element).ok()).ok_or(DECODER)?;
            tune(&dec);
            let mut caps = decoders::caps(Codec::H264);
            caps.make_mut().set("framerate", gst::Fraction::new(30, 1));
            let src = gst_app::AppSrc::builder()
                .caps(&caps)
                .format(gst::Format::Time)
                .is_live(true)
                .do_timestamp(true)
                .block(false)
                .build();
            let part = |name: &str| element(name).map_err(|_| PARTS);
            let parse = part(decoders::parser(Codec::H264))?;
            let newest = part("queue")?;
            newest.set_property("max-size-buffers", 1u32);
            newest.set_property("max-size-bytes", 0u32);
            newest.set_property("max-size-time", 0u64);
            newest.set_property_from_str("leaky", "downstream");
            let (turn, scale, convert) = (part("videoflip")?, part("videoscale")?, part("videoconvert")?);
            scale.set_property("add-borders", true);
            let shape = part("capsfilter")?;
            shape.set_property(
                "caps",
                gst::Caps::builder("video/x-raw")
                    .field("format", "I420")
                    .field("width", size.0 as i32)
                    .field("height", size.1 as i32)
                    .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                    .build(),
            );
            // The device keeps its own buffers.
            let own = part("identity")?;
            own.set_property("drop-allocation", true);
            let chain = [src.clone().upcast(), parse, dec, newest, convert, turn.clone(), scale, shape, own, sink.clone()];
            let pipeline = gst::Pipeline::new();
            let w = Webcam {
                pipeline: pipeline.clone(),
                src,
                turn,
                state: Mutex::new(State { gate: Gate::default(), rotation: 0 }),
            };
            pipeline.add_many(&chain).map_err(|_| PARTS)?;
            gst::Element::link_many(&chain).map_err(|_| PARTS)?;
            if let Some(bus) = pipeline.bus() {
                let sink = sink.downgrade();
                bus.set_sync_handler(move |_, msg| {
                    if let gst::MessageView::Error(e) = msg.view() {
                        let device = sink.upgrade().is_some_and(|s| e.src() == Some(s.upcast_ref()));
                        on_problem(if device {
                            "The webcam device does not take the picture. Is another app feeding it?"
                        } else {
                            "The camera could not be decoded for the webcam"
                        });
                    }
                    gst::BusSyncReply::Drop
                });
            }
            if !track(&pipeline) || pipeline.set_state(gst::State::Playing).is_err() {
                return Err("The webcam device could not be opened");
            }
            Ok(w)
        }

        /// One encoded unit. True when a keyframe is needed to go on.
        pub fn push(&self, data: &[u8], keyframe: bool, config: bool, rotation: u16) -> bool {
            let mut s = lock(&self.state);
            let behind = self.src.find_property("current-level-buffers").is_some()
                && self.src.property::<u64>("current-level-buffers") > MAX_WAITING;
            let data = match s.gate.on_unit(data, keyframe, config, behind) {
                Ok(d) => d,
                Err(need) => return need,
            };
            if std::mem::replace(&mut s.rotation, rotation) != rotation {
                self.turn.set_property_from_str(
                    "video-direction",
                    match rotation {
                        90 => "90r",
                        180 => "180",
                        270 => "90l",
                        _ => "identity",
                    },
                );
            }
            let _ = self.src.push_buffer(gst::Buffer::from_slice(data));
            false
        }
    }

    impl Drop for Webcam {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(not(feature = "wireless-video"))]
mod feed {
    use super::{Path, Problem};

    /// Without a decoder there is no feed.
    pub enum Webcam {}

    impl Webcam {
        pub fn start(_: &Path, _: (u32, u32), _: impl Fn(Problem) + Send + Sync + 'static) -> Result<Webcam, Problem> {
            Err("This build has no video decoder")
        }

        pub fn push(&self, _: &[u8], _: bool, _: bool, _: u16) -> bool {
            match *self {}
        }
    }
}

pub use feed::Webcam;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feed_starts_at_a_keyframe_with_its_parameter_sets() {
        let mut g = Gate::default();
        assert_eq!(g.on_unit(&[9], false, false, false), Err(true), "mid-stream: ask for a keyframe");
        assert_eq!(g.on_unit(&[1, 2], false, true, false), Err(false));
        assert_eq!(g.on_unit(&[5], true, false, false), Ok(vec![1, 2, 5]));
        assert_eq!(g.on_unit(&[6], false, false, false), Ok(vec![6]));
        // Too slow: skip to the next keyframe rather than fall behind.
        assert_eq!(g.on_unit(&[7], false, false, true), Err(true));
        assert_eq!(g.on_unit(&[8], false, false, false), Err(true));
        assert!(g.on_unit(&[5], true, false, false).is_ok());
    }

    /// `CONDUIT_MIRROR_CLIPS=<dir> cargo test -p conduit-gtk video::webcam -- --ignored`
    #[cfg(feature = "wireless-video")]
    #[test]
    #[ignore = "needs clips"]
    fn a_real_stream_arrives_at_the_fixed_size() {
        use gstreamer as gst;
        use gstreamer::prelude::*;
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::{Arc, Mutex};

        gst::init().expect("gst");
        let sink = gst::ElementFactory::make("fakesink").build().expect("fakesink");
        let (n, caps) = (Arc::new(AtomicU32::new(0)), Arc::new(Mutex::new(Vec::<(i32, i32)>::new())));
        let (n2, caps2) = (Arc::clone(&n), Arc::clone(&caps));
        sink.static_pad("sink").expect("pad").add_probe(gst::PadProbeType::BUFFER, move |p, _| {
            n2.fetch_add(1, Ordering::Relaxed);
            if let Some(c) = p.current_caps() {
                let s = c.structure(0).expect("caps");
                let size = (s.get("width").expect("w"), s.get("height").expect("h"));
                let mut l = caps2.lock().expect("caps");
                if l.last() != Some(&size) {
                    l.push(size);
                }
            }
            gst::PadProbeReturn::Ok
        });
        let broken = Arc::new(Mutex::new(None));
        let b = Arc::clone(&broken);
        let w = Webcam::into_sink(sink, (1280, 720), move |p| *b.lock().expect("b") = Some(p)).expect("feed");
        // The phone turns twice: once in the stream, once as a hint.
        for (clip, rotation) in [("1080x2400.h264", 0), ("2400x1080.h264", 0), ("1080x2400.h264", 90)] {
            for (k, u) in super::super::soak::units(clip).into_iter().enumerate().take(60) {
                w.push(&u, k == 0, false, rotation);
                std::thread::sleep(std::time::Duration::from_millis(12));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        let got = n.load(Ordering::Relaxed);
        assert_eq!(*broken.lock().expect("b"), None);
        assert_eq!(*caps.lock().expect("caps"), [(1280, 720)]);
        assert!(got > 100, "{got} of 180");
        println!("{got} of 180 pictures reached the webcam");
    }
}
