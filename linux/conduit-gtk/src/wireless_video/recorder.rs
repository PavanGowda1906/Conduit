//! Records a stream that is already compressed to an MP4 or MKV file: the phone's pictures are copied,
//! never encoded again.
//!
//! ```text
//! video: appsrc ! h264parse|h265parse ! queue ! mux ! filesink
//! sound: appsrc ! (audioconvert ! opusenc, for uncompressed sound) ! queue ! mux
//! ```
//!
//! Used by the camera and the basic view (H.264 through the encrypted link, no sound) and by the full
//! view (H.264 or H.265 with the phone's sound). Packets come in on the threads that receive them. The
//! file starts at the first keyframe with the last parameter sets in front of it, and its clock at zero;
//! when the stream reconnects it goes on in the same file ([`Recorder::reconnected`]). The phone's
//! display rotation is written as an `image-orientation` tag (MP4 honours it).
//!
//! The caller chooses the file name; nothing is logged.

use crate::video::Codec;
use conduit_scrcpy::config::RecordFormat;
use std::path::Path;

/// `image-orientation` tag value for a clockwise display rotation.
pub fn orientation_tag(rotation: u16) -> &'static str {
    match rotation {
        90 => "rotate-90",
        180 => "rotate-180",
        270 => "rotate-270",
        _ => "rotate-0",
    }
}

/// How the phone sends its sound (48 kHz stereo in both cases).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Opus,
    /// Uncompressed; becomes Opus in the file.
    S16,
}

/// What the file will hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub format: RecordFormat,
    pub codec: Codec,
    pub sound: Option<Sound>,
}

/// One access unit, or the parameter sets of the ones that follow (`config` without `keyframe`).
pub struct Unit<'a> {
    pub data: &'a [u8],
    pub pts_us: u64,
    pub keyframe: bool,
    pub config: bool,
    pub rotation: u16,
}

/// Turns the phone's clock into the file's: zero at the first picture, always forward, and without a
/// jump when a reconnected stream counts from somewhere else.
#[derive(Debug, Default)]
struct Timeline {
    /// Phone time of the file's zero (may lie before the phone's own zero).
    base: Option<i128>,
    last: Option<u64>,
    rebase: bool,
    /// The last picture's phone time, and the real time since the first one.
    shown: Option<(i128, u64)>,
    /// A camera and the microphone: they may count from different zeros.
    two_clocks: bool,
    /// How far the sound's clock is behind the pictures', once both were seen.
    apart: Option<i128>,
}

/// Pictures and sound that are further apart than this, by when they came, have two clocks.
const TWO_CLOCKS_US: i128 = 1_000_000;

impl Timeline {
    /// `elapsed_us`: real time since the first picture.
    fn video(&mut self, pts_us: u64, elapsed_us: u64) -> u64 {
        let pts = i128::from(pts_us);
        if self.base.is_none() {
            self.base = Some(pts);
        } else if std::mem::take(&mut self.rebase) {
            self.base = Some(pts - i128::from(elapsed_us));
            self.apart = None;
        }
        self.shown = Some((pts, elapsed_us));
        let at = u64::try_from(pts - self.base.unwrap_or(pts)).unwrap_or(0);
        let at = self.last.map_or(at, |l| at.max(l + 1));
        self.last = Some(at);
        at
    }

    /// Sound shares the pictures' clock; what came before the first picture is left out. Many phones count a
    /// camera's pictures with the time they slept and the microphone without it, which can be hours: then the first
    /// sound is placed by when it came (as scripts/scrcpy-camera-record-clock.patch does).
    fn sound(&mut self, pts_us: u64, elapsed_us: u64) -> Option<u64> {
        let base = self.base?;
        let (shown, at) = self.shown.filter(|_| !self.rebase)?;
        let pts = i128::from(pts_us);
        let apart = *self.apart.get_or_insert_with(|| {
            let skew = (shown - pts) - (i128::from(at) - i128::from(elapsed_us));
            if self.two_clocks && skew.abs() > TWO_CLOCKS_US { skew } else { 0 }
        });
        u64::try_from(pts + apart - base).ok()
    }
}

#[cfg(feature = "wireless-video")]
mod imp {
    use super::*;
    use gstreamer as gst;
    use gstreamer::prelude::*;
    use gstreamer_app as gst_app;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Feed {
        config: Option<Vec<u8>>,
        /// The parameter sets changed: they go in front of the next picture.
        fresh_config: bool,
        started: Option<Instant>,
        time: Timeline,
        last_sound: Option<u64>,
        tagged: bool,
        frames: u64,
    }

    pub struct Recorder {
        pipeline: gst::Pipeline,
        video: gst_app::AppSrc,
        sound: Option<gst_app::AppSrc>,
        feed: Mutex<Feed>,
        finished: Mutex<bool>,
    }

    fn element(name: &str) -> Result<gst::Element, String> {
        gst::ElementFactory::make(name)
            .build()
            .map_err(|_| format!("The GStreamer element {name} is missing (install gst-plugins-good / gst-plugins-bad)"))
    }

    /// Takes everything at once: a slow disk must never hold up the live picture.
    fn source(caps: &gst::Caps) -> gst_app::AppSrc {
        gst_app::AppSrc::builder().caps(caps).format(gst::Format::Time).is_live(true).block(false).max_bytes(32 << 20).build()
    }

    fn queue() -> Result<gst::Element, String> {
        let q = element("queue")?;
        q.set_property("max-size-buffers", 0u32);
        q.set_property("max-size-bytes", 0u32);
        q.set_property("max-size-time", 0u64);
        Ok(q)
    }

    fn chain(p: &gst::Pipeline, list: &[gst::Element], mux: &gst::Element) -> Result<(), String> {
        p.add_many(list).map_err(|_| "Could not build the recording pipeline".to_owned())?;
        gst::Element::link_many(list).map_err(|_| "Could not link the recording pipeline".to_owned())?;
        let last = list.last().ok_or("Could not link the recording pipeline")?;
        last.link(mux).map_err(|_| "Could not link the recording pipeline".to_owned())
    }

    impl Recorder {
        pub fn start(path: &Path, spec: Spec) -> Result<Recorder, String> {
            gst::init().map_err(|_| "GStreamer could not start".to_owned())?;
            // The parameter sets stay in the stream too: when the phone turns, new ones follow with the
            // same number, and a file that keeps only one set can't be played from there on.
            let (media, parser, in_band) = match spec.codec {
                Codec::H264 => ("video/x-h264", "h264parse", "avc3"),
                Codec::H265 => ("video/x-h265", "h265parse", "hev1"),
            };
            let caps = gst::Caps::builder(media).field("stream-format", "byte-stream").field("alignment", "au").build();
            let video = source(&caps);
            let mux = element(match spec.format {
                RecordFormat::Mp4 => "mp4mux",
                RecordFormat::Mkv => "matroskamux",
            })?;
            let sink = element("filesink")?;
            sink.set_property("location", path.to_str().ok_or("The recording path is not valid UTF-8")?);
            sink.set_property("sync", false);
            let pipeline = gst::Pipeline::new();
            pipeline.add_many([&mux, &sink]).map_err(|_| "Could not build the recording pipeline".to_owned())?;
            mux.link(&sink).map_err(|_| "Could not link the recording pipeline".to_owned())?;
            let parse = element(parser)?;
            // Before every key frame, so that seeking past a turn works.
            parse.set_property("config-interval", -1i32);
            let format = element("capsfilter")?;
            format.set_property("caps", gst::Caps::builder(media).field("stream-format", in_band).field("alignment", "au").build());
            chain(&pipeline, &[video.clone().upcast(), parse, format, queue()?], &mux)?;
            let sound = match spec.sound {
                None => None,
                Some(kind) => {
                    let caps = match kind {
                        Sound::Opus => gst::Caps::builder("audio/x-opus")
                            .field("rate", 48_000i32)
                            .field("channels", 2i32)
                            .field("channel-mapping-family", 0i32)
                            .build(),
                        Sound::S16 => gst::Caps::builder("audio/x-raw")
                            .field("format", "S16LE")
                            .field("layout", "interleaved")
                            .field("rate", 48_000i32)
                            .field("channels", 2i32)
                            .build(),
                    };
                    let src = source(&caps);
                    let mut list: Vec<gst::Element> = vec![src.clone().upcast()];
                    if kind == Sound::S16 {
                        let enc = element("opusenc")?;
                        enc.set_property("bitrate", 128_000i32);
                        list.extend([element("audioconvert")?, enc]);
                    }
                    list.push(queue()?);
                    chain(&pipeline, &list, &mux)?;
                    Some(src)
                }
            };
            if pipeline.set_state(gst::State::Playing).is_err() {
                let _ = pipeline.set_state(gst::State::Null);
                return Err("The recording could not start (is the folder writable?)".to_owned());
            }
            Ok(Recorder { pipeline, video, sound, feed: Mutex::default(), finished: Mutex::default() })
        }

        fn feed(&self) -> std::sync::MutexGuard<'_, Feed> {
            self.feed.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// The sound is the microphone beside a camera, whose clocks may differ.
        pub fn expect_two_clocks(&self) {
            self.feed().time.two_clocks = true;
        }

        /// Parameter sets that were sent before the recording began.
        pub fn prime(&self, config: Vec<u8>) {
            let mut f = self.feed();
            f.config.get_or_insert(config);
        }

        /// The next units come from a new connection, with a clock of its own.
        pub fn reconnected(&self) {
            self.feed().time.rebase = true;
        }

        pub fn push_video(&self, u: &Unit<'_>) {
            if u.data.is_empty() {
                return;
            }
            let mut f = self.feed();
            if u.config && !u.keyframe {
                if f.config.as_deref() != Some(u.data) {
                    f.config = Some(u.data.to_vec());
                    f.fresh_config = f.started.is_some();
                }
                return;
            }
            // After a reconnect the old pictures are no reference either.
            if (f.started.is_none() || f.time.rebase) && !u.keyframe {
                return;
            }
            let first = f.started.is_none();
            let elapsed = f.started.get_or_insert_with(Instant::now).elapsed();
            let data = if first || std::mem::take(&mut f.fresh_config) {
                let mut d = f.config.clone().unwrap_or_default();
                d.extend_from_slice(u.data);
                d
            } else {
                u.data.to_vec()
            };
            if !f.tagged {
                f.tagged = true;
                let mut tags = gst::TagList::new();
                if let Some(t) = tags.get_mut() {
                    t.add::<gst::tags::ImageOrientation>(&orientation_tag(u.rotation), gst::TagMergeMode::Replace);
                }
                let _ = self.video.send_event(gst::event::Tag::new(tags));
            }
            let at = f.time.video(u.pts_us, u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX));
            let mut buffer = gst::Buffer::from_mut_slice(data);
            if let Some(b) = buffer.get_mut() {
                b.set_pts(gst::ClockTime::from_useconds(at));
                // Phones send no reordered pictures.
                b.set_dts(gst::ClockTime::from_useconds(at));
                if !u.keyframe {
                    b.set_flags(gst::BufferFlags::DELTA_UNIT);
                }
            }
            f.frames += 1;
            let _ = self.video.push_buffer(buffer);
        }

        pub fn push_sound(&self, data: &[u8], pts_us: u64) {
            let Some(src) = &self.sound else { return };
            let mut f = self.feed();
            let Some(elapsed) = f.started.map(|t| t.elapsed()) else { return };
            let Some(at) = f.time.sound(pts_us, u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX)) else { return };
            let at = f.last_sound.map_or(at, |l| at.max(l + 1));
            f.last_sound = Some(at);
            let mut buffer = gst::Buffer::from_mut_slice(data.to_vec());
            if let Some(b) = buffer.get_mut() {
                b.set_pts(gst::ClockTime::from_useconds(at));
            }
            let _ = src.push_buffer(buffer);
        }

        /// Pictures written so far.
        pub fn frames(&self) -> u64 {
            self.feed().frames
        }

        /// Ends the file (the MP4 index is written here). Blocks for up to ten seconds: not for the
        /// main thread. Returns the number of pictures. A second call waits for the first: the app
        /// may quit while a file is being finished.
        pub fn finish(&self) -> u64 {
            let mut finished = self.finished.lock().unwrap_or_else(|e| e.into_inner());
            if std::mem::replace(&mut *finished, true) {
                return self.frames();
            }
            let _ = self.video.end_of_stream();
            if let Some(s) = &self.sound {
                let _ = s.end_of_stream();
            }
            if let Some(bus) = self.pipeline.bus() {
                let _ = bus.timed_pop_filtered(
                    gst::ClockTime::try_from(Duration::from_secs(10)).ok(),
                    &[gst::MessageType::Eos, gst::MessageType::Error],
                );
            }
            let _ = self.pipeline.set_state(gst::State::Null);
            self.frames()
        }
    }

    impl Drop for Recorder {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }
}

#[cfg(not(feature = "wireless-video"))]
mod imp {
    use super::*;

    /// Without the decoder feature nothing can be recorded.
    pub struct Recorder;

    impl Recorder {
        pub fn start(_path: &Path, _spec: Spec) -> Result<Recorder, String> {
            Err("This build has no video support".to_owned())
        }

        pub fn expect_two_clocks(&self) {}
        pub fn prime(&self, _config: Vec<u8>) {}
        pub fn reconnected(&self) {}
        pub fn push_video(&self, _u: &Unit<'_>) {}
        pub fn push_sound(&self, _data: &[u8], _pts_us: u64) {}

        pub fn frames(&self) -> u64 {
            0
        }

        pub fn finish(&self) -> u64 {
            0
        }
    }
}

pub use imp::Recorder;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orientation_tags() {
        assert_eq!(orientation_tag(90), "rotate-90");
        assert_eq!(orientation_tag(0), "rotate-0");
        assert_eq!(orientation_tag(45), "rotate-0");
    }

    #[test]
    fn the_files_clock_only_goes_forward() {
        let mut t = Timeline::default();
        assert_eq!(t.sound(5, 0), None, "nothing before the first picture");
        assert_eq!(t.video(1_000_000, 0), 0);
        assert_eq!(t.video(1_016_000, 16_000), 16_000);
        assert_eq!(t.sound(1_020_000, 20_000), Some(20_000));
        assert_eq!(t.sound(900_000, 21_000), None);
        assert_eq!(t.video(1_000_000, 17_000), 16_001, "never back");
        // A new connection that counts from zero goes on where the file is by now.
        t.rebase = true;
        assert_eq!(t.sound(10, 2_000_000), None);
        assert_eq!(t.video(40, 3_000_000), 3_000_000);
        assert_eq!(t.sound(20_040, 3_020_000), Some(3_020_000));
        assert_eq!(t.video(16_040, 3_016_000), 3_016_000);
    }

    #[test]
    fn a_camera_and_a_microphone_with_two_clocks_fit_together() {
        const SLEPT: u64 = 7 * 3_600_000_000;
        let camera = || Timeline { two_clocks: true, ..Timeline::default() };
        let mut t = camera();
        assert_eq!(t.video(SLEPT + 5_000_000, 0), 0);
        assert_eq!(t.video(SLEPT + 5_033_000, 33_000), 33_000);
        // Hours behind, but it came 10 ms after that picture.
        assert_eq!(t.sound(5_040_000, 43_000), Some(43_000));
        // From then on by its own clock, however late it comes.
        assert_eq!(t.sound(5_060_000, 900_000), Some(63_000));
        // The other way round.
        let mut t = camera();
        t.video(5_000_000, 0);
        assert_eq!(t.sound(SLEPT, 20_000), Some(20_000));
        // One clock, and a picture that stood still for a while: nothing is moved.
        let mut t = camera();
        t.video(5_000_000, 0);
        assert_eq!(t.sound(14_000_000, 9_100_000), Some(9_000_000));
        // Each connection has its own pair.
        let mut t = camera();
        t.video(SLEPT, 0);
        assert_eq!(t.sound(1_000, 1_000), Some(1_000));
        t.rebase = true;
        t.video(500, 2_000_000);
        assert_eq!(t.sound(700, 2_000_200), Some(2_000_200));
        // The phone's screen and its sound have one clock: a picture that comes late is only late.
        let mut t = Timeline::default();
        t.video(5_000_000, 0);
        assert_eq!(t.sound(6_500_000, 0), Some(1_500_000));
    }
}

/// Real files, checked with `ffprobe`: `CONDUIT_MIRROR_CLIPS=<dir with 1080x2400.h264, 2400x1080.h264 and
/// 1080x2400.h265> cargo test -p conduit-gtk recorded_files -- --ignored`.
#[cfg(all(test, feature = "wireless-video"))]
mod files {
    use super::*;
    use std::path::PathBuf;

    /// Splits an Annex B file at its start codes into parameter sets and pictures (one slice each).
    fn units(path: PathBuf, h265: bool) -> Vec<(Vec<u8>, bool, bool)> {
        let d = std::fs::read(path).expect("clip");
        let mut at: Vec<usize> = (0..d.len() - 4).filter(|i| d[*i..i + 3] == [0, 0, 1]).collect();
        at.push(d.len());
        let mut out: Vec<(Vec<u8>, bool, bool)> = Vec::new();
        for w in at.windows(2) {
            let head = d[w[0] + 3];
            let (kind, config, key) = if h265 {
                let k = (head >> 1) & 0x3f;
                (k, (32..=34).contains(&k), (16..=21).contains(&k))
            } else {
                let k = head & 0x1f;
                (k, k == 7 || k == 8, k == 5)
            };
            // Delimiters and SEI are not needed.
            let skip = if h265 { kind >= 35 } else { kind == 6 || kind == 9 };
            if skip {
                continue;
            }
            // First slice of a picture: first_mb / first_slice flag is set.
            let first = d.get(w[0] + if h265 { 5 } else { 4 }).is_some_and(|b| b & 0x80 != 0);
            let mut nal = vec![0, 0, 0, 1];
            nal.extend_from_slice(&d[w[0] + 3..w[1]]);
            match out.last_mut() {
                Some(l) if (config && l.1) || (!config && !l.1 && !first) => l.0.extend(nal),
                _ => out.push((nal, config, key)),
            }
        }
        out
    }

    fn probe(path: &Path) -> String {
        let o = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-count_frames", "-show_entries", "stream=codec_name,width,height,nb_read_frames:format=duration", "-of", "csv"])
            .arg(path)
            .output()
            .expect("ffprobe");
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
    }

    #[test]
    #[ignore = "needs clips and ffprobe"]
    fn recorded_files() {
        let dir = PathBuf::from(std::env::var_os("CONDUIT_MIRROR_CLIPS").expect("CONDUIT_MIRROR_CLIPS"));
        let out = std::env::temp_dir().join(format!("conduit-rec-{}", std::process::id()));
        std::fs::create_dir_all(&out).expect("dir");
        let take = |u: Vec<(Vec<u8>, bool, bool)>| u.into_iter().take(80).collect::<Vec<_>>();
        let h264 = take(units(dir.join("1080x2400.h264"), false));
        let turned = take(units(dir.join("2400x1080.h264"), false));
        let h265 = take(units(dir.join("1080x2400.h265"), true));
        for format in [RecordFormat::Mp4, RecordFormat::Mkv] {
            for (name, codec, sound, parts) in [
                ("plain", Codec::H264, None, vec![&h264]),
                ("hevc", Codec::H265, Some(Sound::S16), vec![&h265]),
                ("turned", Codec::H264, Some(Sound::S16), vec![&h264, &turned]),
            ] {
                let path = out.join(format!("{name}.{format:?}"));
                let r = Recorder::start(&path, Spec { format, codec, sound }).expect("start");
                let mut pts = 5_000_000u64;
                let mut pictures = 0;
                for (data, config, keyframe) in parts.into_iter().flatten() {
                    r.push_video(&Unit { data, pts_us: pts, keyframe: *keyframe, config: *config, rotation: 0 });
                    if !config {
                        pictures += 1;
                        r.push_sound(&[7u8; 3200], pts);
                        pts += 16_667;
                    }
                }
                assert_eq!(r.finish(), pictures);
                // Every picture is there and decodes, also after the turn.
                let seen = probe(&path);
                println!("{name} {format:?}\n{seen}");
                let video = seen.lines().find(|l| l.contains(",1080,2400,")).expect("video");
                assert!(video.ends_with(&format!(",{pictures}")) && !seen.contains("error"), "{name} {format:?}: {seen}");
                // The page that lists recordings can show it.
                let kind = crate::mirror::captures::Kind::ScreenRecording;
                let c = crate::mirror::captures::Capture { path, kind, at: std::time::SystemTime::UNIX_EPOCH };
                let p = crate::mirror::captures::preview(&c).expect("preview");
                let (w, h) = (gtk::prelude::TextureExt::width(&p.picture), gtk::prelude::TextureExt::height(&p.picture));
                println!("preview {w}x{h}, {:?} s", p.seconds);
                assert!(h == 480 && (214..=218).contains(&w) && p.seconds.is_some());
            }
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}
