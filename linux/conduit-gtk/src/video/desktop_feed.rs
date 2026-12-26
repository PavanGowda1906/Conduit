//! This computer's own screen as JPEG pictures, for the phone's Remote PC page, where `grim` can't
//! take them: from the desktop's screen sharing (PipeWire) or from an X11 session.
//!
//! ```text
//! source ! appsink (the newest raw picture)      when the phone took the last one:
//!                                                appsrc ! scale ! convert ! jpegenc ! appsink
//! ```
//!
//! A picture is scaled and encoded only when it is about to be sent, so a slow link costs nothing but
//! pictures. Compositors send one only when something changed: the newest is kept until it was sent,
//! so the phone always ends up with what the screen shows now.
//!
//! Privacy: pictures stay in memory and are never logged or written anywhere.

#[cfg(feature = "wireless-video")]
use std::os::fd::OwnedFd;

pub type Problem = &'static str;

/// Why this computer can't make pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lack {
    /// Built without GStreamer, or it does not start.
    Build,
    /// This GStreamer element is not installed.
    Element(&'static str),
}

/// One picture, ready to send. No `Debug`: it is the screen.
pub struct Picture {
    pub jpeg: Vec<u8>,
    pub width: u16,
    pub height: u16,
}

/// The screen's pixels scaled so the longer edge is at most `max_edge`; never enlarged. Even numbers.
/// (The Mac's `RemotePcPicture.size`.)
#[cfg(any(test, feature = "wireless-video"))]
pub fn size(width: u32, height: u32, max_edge: u32) -> Option<(u32, u32)> {
    if width < 2 || height < 2 || max_edge < 2 {
        return None;
    }
    let scale = (f64::from(max_edge) / f64::from(width.max(height))).min(1.0);
    let even = |v: u32| ((f64::from(v) * scale / 2.0).round() as u32 * 2).max(2);
    Some((even(width), even(height)))
}

#[cfg(feature = "wireless-video")]
mod feed {
    use super::super::lock;
    use super::super::pipeline::{element, track};
    use super::{size, Lack, OwnedFd, Picture, Problem};
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use gstreamer_video as gst_video;
    use std::os::fd::AsRawFd;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::sync::Notify;

    const PARTS: Problem = "The screen view needs the GStreamer base and good plugins";
    const BROKEN: Problem = "The picture of the screen could not be made";

    pub enum Source {
        /// The connection and the node the desktop handed out.
        PipeWire { fd: OwnedFd, node: u32 },
        /// The screen of the X11 session (`DISPLAY`): all monitors. X11 asks nobody.
        X11 { fps: u8 },
    }

    /// What is missing for one of the two sources. GStreamer looks for plugins only once, when it
    /// starts, which may take a moment: not for the main thread.
    pub fn lacks(pipewire: bool) -> Option<Lack> {
        if gst::init().is_err() {
            return Some(Lack::Build);
        }
        let source = if pipewire { "pipewiresrc" } else { "ximagesrc" };
        let needed = ["appsink", "appsrc", "videoscale", "videoconvert", "jpegenc", source];
        needed.into_iter().find(|n| gst::ElementFactory::find(n).is_none()).map(Lack::Element)
    }

    #[derive(Default)]
    struct Shared {
        newest: Mutex<Option<gst::Sample>>,
        over: AtomicBool,
        changed: Notify,
    }

    impl Shared {
        fn end(&self) {
            self.over.store(true, Ordering::Release);
            self.changed.notify_one();
        }
    }

    /// A running source. Dropping it stops everything (blocks for a moment).
    pub struct Feed {
        pipeline: gst::Pipeline,
        shared: Arc<Shared>,
        encoder: Mutex<Option<Encoder>>,
        /// `pipewiresrc` reads from it: it has to outlive the pipeline.
        _fd: Option<OwnedFd>,
    }

    impl Feed {
        /// Blocks for a moment: not for the main thread.
        pub fn start(source: Source) -> Result<Feed, Problem> {
            gst::init().map_err(|_| "GStreamer could not start")?;
            match source {
                Source::PipeWire { fd, node } => {
                    let src = element("pipewiresrc").map_err(|_| "GStreamer's PipeWire plugin is missing")?;
                    set(&src, "fd", fd.as_raw_fd())?;
                    set(&src, "path", node.to_string())?;
                    Feed::of(&[src], Some(fd))
                }
                Source::X11 { fps } => Feed::of(&x11(fps)?, None),
            }
        }

        /// Pictures of whatever `chain` makes.
        pub(crate) fn of(chain: &[gst::Element], fd: Option<OwnedFd>) -> Result<Feed, Problem> {
            let shared = Arc::new(Shared::default());
            let (fresh, eos) = (Arc::clone(&shared), Arc::clone(&shared));
            let calls = gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    *lock(&fresh.newest) = Some(sample);
                    fresh.changed.notify_one();
                    Ok(gst::FlowSuccess::Ok)
                })
                .eos(move |_| eos.end())
                .build();
            let sink = gst_app::AppSink::builder()
                .caps(&gst_video::VideoCapsBuilder::new().build())
                .sync(false)
                .max_buffers(1)
                .drop(true)
                .callbacks(calls)
                .build();
            let pipeline = gst::Pipeline::new();
            let feed = Feed { pipeline: pipeline.clone(), shared: Arc::clone(&shared), encoder: Mutex::default(), _fd: fd };
            let mut all = chain.to_vec();
            all.push(sink.upcast());
            pipeline.add_many(&all).map_err(|_| PARTS)?;
            gst::Element::link_many(&all).map_err(|_| PARTS)?;
            if let Some(bus) = pipeline.bus() {
                bus.set_sync_handler(move |_, msg| {
                    if matches!(msg.view(), gst::MessageView::Error(_)) {
                        shared.end();
                    }
                    gst::BusSyncReply::Drop
                });
            }
            if !track(&pipeline) || pipeline.set_state(gst::State::Playing).is_err() {
                return Err("The screen could not be opened");
            }
            Ok(feed)
        }

        /// Waits for a picture that was not taken yet. False: there will be none any more.
        pub async fn changed(&self) -> bool {
            loop {
                if self.shared.over.load(Ordering::Acquire) {
                    return false;
                }
                if lock(&self.shared.newest).is_some() {
                    return true;
                }
                self.shared.changed.notified().await;
            }
        }

        /// The newest picture, as large as the phone wants it. `None`: it was taken already. Blocks.
        pub fn take(&self, max_edge: u32, quality: u8) -> Option<Result<Picture, Problem>> {
            let sample = lock(&self.shared.newest).take()?;
            let mut slot = lock(&self.encoder);
            let made = encode(&mut slot, &sample, max_edge, quality);
            if made.is_err() {
                *slot = None;
            }
            Some(made)
        }
    }

    impl Drop for Feed {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }

    pub(super) fn x11(fps: u8) -> Result<[gst::Element; 2], Problem> {
        let src = element("ximagesrc").map_err(|_| PARTS)?;
        set(&src, "show-pointer", true)?;
        // Whole pictures: with a compositor the changed parts cost more than they save.
        set(&src, "use-damage", false)?;
        let rate = element("capsfilter").map_err(|_| PARTS)?;
        let caps = gst::Caps::builder("video/x-raw").field("framerate", gst::Fraction::new(i32::from(fps.max(1)), 1));
        rate.set_property("caps", caps.build());
        Ok([src, rate])
    }

    /// Like `set_property`, for elements that differ between versions: no panic.
    fn set<T: Into<gst::glib::Value> + gst::glib::types::StaticType>(e: &gst::Element, name: &str, value: T) -> Result<(), Problem> {
        if !e.find_property(name).is_some_and(|p| p.value_type() == T::static_type()) {
            return Err("This version of the GStreamer plugin is not supported");
        }
        e.set_property(name, value.into());
        Ok(())
    }

    fn encode(slot: &mut Option<Encoder>, sample: &gst::Sample, max_edge: u32, quality: u8) -> Result<Picture, Problem> {
        let caps = sample.caps().ok_or(BROKEN)?;
        let info = gst_video::VideoInfo::from_caps(caps).map_err(|_| BROKEN)?;
        let wanted = (size(info.width(), info.height(), max_edge).ok_or(BROKEN)?, quality.clamp(1, 100));
        if slot.as_ref().is_none_or(|e| e.makes != wanted) {
            *slot = Some(Encoder::new(wanted.0, wanted.1)?);
        }
        slot.as_mut().ok_or(BROKEN)?.encode(sample, caps)
    }

    /// Pictures of one size and quality: one in, one out.
    struct Encoder {
        makes: ((u32, u32), u8),
        pipeline: gst::Pipeline,
        src: gst_app::AppSrc,
        sink: gst_app::AppSink,
        count: u64,
    }

    impl Encoder {
        fn new((width, height): (u32, u32), quality: u8) -> Result<Encoder, Problem> {
            let part = |name: &str| element(name).map_err(|_| PARTS);
            let src = gst_app::AppSrc::builder().format(gst::Format::Time).build();
            let (scale, convert, shape, jpeg) = (part("videoscale")?, part("videoconvert")?, part("capsfilter")?, part("jpegenc")?);
            // The size is rounded to even numbers: no black line for the missing pixel.
            set(&scale, "add-borders", false)?;
            shape.set_property(
                "caps",
                gst::Caps::builder("video/x-raw")
                    .field("format", "I420")
                    .field("width", width as i32)
                    .field("height", height as i32)
                    .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                    // JPEG's own colours: full range, BT.601.
                    .field("colorimetry", "1:4:0:0")
                    .build(),
            );
            set(&jpeg, "quality", i32::from(quality))?;
            let sink = gst_app::AppSink::builder().sync(false).max_buffers(1).build();
            let pipeline = gst::Pipeline::new();
            let e = Encoder { makes: ((width, height), quality), pipeline: pipeline.clone(), src: src.clone(), sink: sink.clone(), count: 0 };
            let chain = [src.upcast(), scale, convert, shape, jpeg, sink.upcast()];
            pipeline.add_many(&chain).map_err(|_| PARTS)?;
            gst::Element::link_many(&chain).map_err(|_| PARTS)?;
            if !track(&pipeline) || pipeline.set_state(gst::State::Playing).is_err() {
                return Err(BROKEN);
            }
            Ok(e)
        }

        fn encode(&mut self, sample: &gst::Sample, caps: &gst::CapsRef) -> Result<Picture, Problem> {
            // The pixels are shared, the time stamp is ours: it only has to grow.
            let mut buffer = sample.buffer().ok_or(BROKEN)?.copy();
            {
                let b = buffer.make_mut();
                b.set_pts(gst::ClockTime::from_mseconds(self.count));
                b.set_dts(None);
                b.set_duration(None);
            }
            self.count += 1;
            if self.src.caps().as_deref() != Some(caps) {
                self.src.set_caps(Some(&caps.to_owned()));
            }
            self.src.push_buffer(buffer).map_err(|_| BROKEN)?;
            let made = self.sink.try_pull_sample(gst::ClockTime::from_seconds(5)).ok_or(BROKEN)?;
            let jpeg = made.buffer().ok_or(BROKEN)?.map_readable().map_err(|_| BROKEN)?.to_vec();
            let ((width, height), _) = self.makes;
            let small = |v: u32| u16::try_from(v).map_err(|_| BROKEN);
            Ok(Picture { jpeg, width: small(width)?, height: small(height)? })
        }
    }

    impl Drop for Encoder {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(not(feature = "wireless-video"))]
mod feed {
    use super::{Lack, Picture, Problem};
    use std::os::fd::OwnedFd;

    pub enum Source {
        PipeWire { fd: OwnedFd, node: u32 },
        X11 { fps: u8 },
    }

    pub fn lacks(_pipewire: bool) -> Option<Lack> {
        Some(Lack::Build)
    }

    /// Without GStreamer there are no pictures.
    pub enum Feed {}

    impl Feed {
        pub fn start(source: Source) -> Result<Feed, Problem> {
            match source {
                Source::PipeWire { fd: _, node: _ } | Source::X11 { fps: _ } => Err("This build has no GStreamer"),
            }
        }

        pub async fn changed(&self) -> bool {
            match *self {}
        }

        pub fn take(&self, _: u32, _: u8) -> Option<Result<Picture, Problem>> {
            match *self {}
        }
    }
}

pub use feed::{lacks, Feed, Source};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_picture_fits_what_the_phone_asks_for() {
        assert_eq!(size(2560, 1664, 1600), Some((1600, 1040)));
        assert_eq!(size(1000, 2000, 1600), Some((800, 1600)));
        assert_eq!(size(1280, 800, 1600), Some((1280, 800)), "never larger");
        assert_eq!(size(0, 0, 1600), None);
    }
}

#[cfg(all(test, feature = "wireless-video"))]
pub(crate) mod live_tests {
    use super::super::pipeline::element;
    use super::*;
    use conduit_protocol::remote_pc::jpeg_dimensions;
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use std::time::Duration;

    /// A screen of one colour (`0xAARRGGBB`), and the element to change it.
    pub(crate) fn screen(width: i32, height: i32, colour: u32) -> (Feed, gst::Element) {
        gst::init().expect("gst");
        let src = element("videotestsrc").expect("videotestsrc");
        src.set_property("is-live", true);
        src.set_property_from_str("pattern", "solid-color");
        src.set_property("foreground-color", colour);
        let shape = element("capsfilter").expect("capsfilter");
        shape.set_property("caps", shape_of(width, height));
        (Feed::of(&[src.clone(), shape], None).expect("feed"), src)
    }

    fn shape_of(width: i32, height: i32) -> gst::Caps {
        let caps = gst::Caps::builder("video/x-raw").field("format", "BGRx").field("width", width).field("height", height);
        caps.field("framerate", gst::Fraction::new(30, 1)).build()
    }

    /// The colour in the middle of a JPEG.
    fn middle(p: &Picture) -> [u8; 3] {
        let src = gst_app::AppSrc::builder().caps(&gst::Caps::new_empty_simple("image/jpeg")).format(gst::Format::Time).build();
        let sink = gst_app::AppSink::builder().caps(&gst::Caps::builder("video/x-raw").field("format", "RGB").build()).sync(false).build();
        let (dec, convert) = (element("jpegdec").expect("jpegdec"), element("videoconvert").expect("videoconvert"));
        let pipeline = gst::Pipeline::new();
        let chain = [src.clone().upcast(), dec, convert, sink.clone().upcast()];
        pipeline.add_many(&chain).expect("add");
        gst::Element::link_many(&chain).expect("link");
        pipeline.set_state(gst::State::Playing).expect("play");
        src.push_buffer(gst::Buffer::from_slice(p.jpeg.clone())).expect("push");
        src.end_of_stream().expect("eos");
        let sample = sink.try_pull_sample(gst::ClockTime::from_seconds(5)).expect("decoded");
        let info = gstreamer_video::VideoInfo::from_caps(sample.caps().expect("caps")).expect("info");
        let map = sample.buffer().expect("buffer").map_readable().expect("map");
        let at = info.height() as usize / 2 * info.stride()[0] as usize + info.width() as usize / 2 * 3;
        let rgb = [map[at], map[at + 1], map[at + 2]];
        drop(map);
        let _ = pipeline.set_state(gst::State::Null);
        rgb
    }

    fn near(got: [u8; 3], want: [u8; 3]) -> bool {
        got.iter().zip(want).all(|(g, w)| g.abs_diff(w) < 12)
    }

    async fn next(feed: &Feed, max_edge: u32) -> Picture {
        assert!(tokio::time::timeout(Duration::from_secs(5), feed.changed()).await.expect("a picture in time"));
        feed.take(max_edge, 60).expect("a new one").unwrap_or_else(|p| panic!("{p}"))
    }

    #[tokio::test]
    async fn pictures_have_the_size_and_the_colours_of_the_screen() {
        let (feed, _) = screen(2560, 1664, 0xFFFF_FFFF);
        let p = next(&feed, 1600).await;
        assert_eq!((p.width, p.height), (1600, 1040));
        assert_eq!(jpeg_dimensions(&p.jpeg), Some((1600, 1040)));
        let white = middle(&p);
        assert!(near(white, [255, 255, 255]), "white is white, not grey: {white:?}");
        // The phone turned: another size from the same screen.
        let p = next(&feed, 640).await;
        assert_eq!(jpeg_dimensions(&p.jpeg), Some((640, 416)));
        let (feed, _) = screen(1366, 768, 0xFFFF_0000);
        let red = middle(&next(&feed, 1600).await);
        assert!(near(red, [255, 0, 0]), "{red:?}");
    }

    #[tokio::test]
    async fn only_the_newest_picture_is_kept() {
        let (feed, src) = screen(640, 360, 0xFFFF_0000);
        assert!(near(middle(&next(&feed, 640).await), [255, 0, 0]));
        // The phone is slow; meanwhile the screen changed, long ago.
        src.set_property("foreground-color", 0xFF00_00FFu32);
        tokio::time::sleep(Duration::from_millis(400)).await;
        src.set_state(gst::State::Paused).expect("nothing changes any more");
        tokio::time::sleep(Duration::from_millis(100)).await;
        let last = next(&feed, 640).await;
        assert!(near(middle(&last), [0, 0, 255]), "not an old one");
        assert!(feed.take(640, 60).is_none(), "and nothing older waits behind it");
        assert!(tokio::time::timeout(Duration::from_millis(100), feed.changed()).await.is_err(), "no change, no picture");
    }

    #[tokio::test]
    async fn a_screen_of_another_size_goes_on() {
        let (feed, src) = screen(1280, 720, 0xFFFF_FFFF);
        assert_eq!(next(&feed, 1600).await.width, 1280);
        let shape = src.static_pad("src").and_then(|p| p.peer()).and_then(|p| p.parent_element()).expect("shape");
        shape.set_property("caps", shape_of(800, 600));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let p = next(&feed, 1600).await;
        assert_eq!((p.width, p.height), (800, 600));
        assert_eq!(jpeg_dimensions(&p.jpeg), Some((800, 600)));
    }

    #[tokio::test]
    async fn stopping_leaves_nothing_running() {
        let (feed, src) = screen(640, 360, 0xFFFF_FFFF);
        let _ = next(&feed, 640).await;
        let pipeline = src.parent().expect("pipeline").downgrade();
        drop(feed);
        assert_eq!(src.current_state(), gst::State::Null);
        drop(src);
        assert!(pipeline.upgrade().is_none(), "nobody holds the pipeline");
    }

    #[tokio::test]
    async fn a_source_that_ends_or_breaks_is_noticed() {
        let (feed, src) = screen(640, 360, 0xFFFF_FFFF);
        src.send_event(gst::event::Eos::new());
        let over = async { while feed.changed().await { let _ = feed.take(640, 60); } };
        tokio::time::timeout(Duration::from_secs(5), over).await.expect("the end is noticed");

        let (feed, src) = screen(640, 360, 0xFFFF_FFFF);
        gst::element_error!(src, gst::ResourceError::Read, ["gone"]);
        let over = async { while feed.changed().await { let _ = feed.take(640, 60); } };
        tokio::time::timeout(Duration::from_secs(5), over).await.expect("the error is noticed");
    }

    #[test]
    fn only_the_pipewire_plugin_may_be_missing() {
        // It has a package of its own; the rest comes with what Conduit needs anyway.
        assert!(matches!(lacks(true), None | Some(Lack::Element("pipewiresrc"))));
        assert_eq!(lacks(false), None);
        // Not started: that would look at the screen of whoever runs the tests.
        assert!(feed::x11(5).is_ok());
    }
}
