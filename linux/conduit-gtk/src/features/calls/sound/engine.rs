//! This computer's side of a call's sound, by GStreamer: microphone and speakers with the echo taken out, the file of
//! a recording, and the list of devices. Sound is never logged; only the file of a recording has any.
//!
//! Everything here that opens or closes a device may take a while: not on the main thread.

use super::rules::Device;
use conduit_mirror::call_sound::RATE;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// This build has it.
pub const IS_BUILT: bool = true;

/// How late the other side may come from the phone before it is heard as a gap.
const IN_HAND: Duration = Duration::from_millis(60);
/// How far ahead it may pile up after such a gap; the rest is left out, or the call would stay that much behind.
const AHEAD: Duration = Duration::from_millis(120);
/// What waits for the speakers at most: more would only be a longer delay.
const PILE: Duration = Duration::from_millis(240);
/// A device that has not opened by then won't.
const OPENS: Duration = Duration::from_secs(4);
/// A recording that can't be closed by then stays as it is; it can be played all the same.
const CLOSES: Duration = Duration::from_secs(5);

fn make(name: &str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(name).build().map_err(|_| format!("the GStreamer element {name} is missing"))
}

fn start() -> Result<(), String> {
    gst::init().map_err(|_| "GStreamer could not start".to_owned())
}

fn pcm() -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "S16LE")
        .field("layout", "interleaved")
        .field("rate", i32::try_from(RATE).unwrap_or(48_000))
        .field("channels", 1i32)
        .build()
}

fn bytes(samples: &[i16]) -> gst::Buffer {
    gst::Buffer::from_mut_slice(samples.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<u8>>())
}

fn link(pipeline: &gst::Pipeline, chain: &[gst::Element]) -> Result<(), String> {
    pipeline.add_many(chain).and_then(|()| gst::Element::link_many(chain)).map_err(|_| "its parts don't fit together".to_owned())
}

/// The other person hears no echo of themselves from this computer's speakers.
pub fn removes_echo() -> bool {
    start().is_ok() && ["webrtcdsp", "webrtcechoprobe"].iter().all(|n| gst::ElementFactory::find(n).is_some())
}

// ---- Talking ---------------------------------------------------------------------------------------------------

/// Names of the sound server; `None`: whatever the system uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    pub microphone: Option<String>,
    pub speaker: Option<String>,
}

/// This computer's microphone and speakers for one call. Dropping it lets go of both.
pub struct Voice {
    pipeline: gst::Pipeline,
    input: VoiceInput,
}

/// When each piece of the other side's sound is played: right after the one before, however unevenly they come. The
/// echo is found by these times, so they have to be exact; the time a piece came at is not.
#[derive(Debug, Default)]
struct Timeline {
    next: Duration,
}

impl Timeline {
    /// When this piece plays, and whether there is a gap before it. `None`: there is too much already.
    fn place(&mut self, now: Duration, long: Duration) -> Option<(Duration, bool)> {
        if self.next > now + AHEAD {
            return None;
        }
        let is_late = self.next + IN_HAND < now;
        let at = if is_late { now } else { self.next };
        self.next = at + long;
        Some((at, is_late))
    }
}

/// Where the other side goes: any thread, never blocks.
#[derive(Clone)]
pub struct VoiceInput {
    to: gst_app::AppSrc,
    times: Arc<Mutex<Timeline>>,
}

impl VoiceInput {
    pub fn play(&self, samples: &[i16]) {
        // It only piles up when the output is gone; then it is worthless.
        if self.to.current_level_bytes() >= u64::from(RATE) {
            return;
        }
        let long = Duration::from_nanos(samples.len() as u64 * 1_000_000_000 / u64::from(RATE));
        let now = self.to.current_running_time().map_or(Duration::ZERO, Duration::from);
        let mut times = self.times.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((at, is_after_gap)) = times.place(now, long) else { return };
        let mut buffer = bytes(samples);
        if let Some(b) = buffer.get_mut() {
            b.set_pts(gst::ClockTime::try_from(at).ok());
            b.set_duration(gst::ClockTime::try_from(long).ok());
            if is_after_gap {
                b.set_flags(gst::BufferFlags::DISCONT);
            }
        }
        // Still locked: they go in the order of their times.
        let _ = self.to.push_buffer(buffer);
    }
}

impl Voice {
    /// `on_voice` gets the microphone's sound, `on_trouble` a device that stops working later. Both on threads of
    /// GStreamer's.
    pub fn open(
        devices: &Devices,
        on_voice: impl Fn(&[i16]) + Send + Sync + 'static,
        on_trouble: impl Fn() + Send + Sync + 'static,
    ) -> Result<Voice, String> {
        start()?;
        let microphone = device("pulsesrc", "autoaudiosrc", devices.microphone.as_deref())?;
        let speaker = device("pulsesink", "autoaudiosink", devices.speaker.as_deref())?;
        Voice::between(microphone, speaker, on_voice, on_trouble)
    }

    pub(super) fn between(
        microphone: gst::Element,
        speaker: gst::Element,
        on_voice: impl Fn(&[i16]) + Send + Sync + 'static,
        on_trouble: impl Fn() + Send + Sync + 'static,
    ) -> Result<Voice, String> {
        let pipeline = gst::Pipeline::new();
        // The echo is looked for by when something was played, so both ends share one clock and keep to its times.
        let input = gst_app::AppSrc::builder()
            .caps(&pcm())
            .format(gst::Format::Time)
            .is_live(true)
            .block(false)
            .min_latency(i64::try_from(IN_HAND.as_nanos()).unwrap_or(0))
            .build();
        let queue = make("queue")?;
        queue.set_property("max-size-buffers", 0u32);
        queue.set_property("max-size-bytes", 0u32);
        queue.set_property("max-size-time", u64::try_from(PILE.as_nanos()).unwrap_or(0));
        queue.set_property_from_str("leaky", "downstream");
        let same = |caps: &gst::Caps| {
            make("capsfilter").inspect(|f| {
                f.set_property("caps", caps);
            })
        };
        let mut out = vec![input.clone().upcast(), queue, make("audioconvert")?, same(&pcm())?];
        let mut mine = vec![microphone, make("audioconvert")?, make("audioresample")?, same(&pcm())?];
        if removes_echo() {
            static RUNS: AtomicU32 = AtomicU32::new(0);
            let name = format!("conduit-call-{}", RUNS.fetch_add(1, Ordering::Relaxed));
            out.push(gst::ElementFactory::make("webrtcechoprobe").name(&name).build().map_err(|e| e.to_string())?);
            let clean = make("webrtcdsp")?;
            clean.set_property("probe", &name);
            // It would also make what is left of an echo loud again. How loud a microphone is, the system says.
            clean.set_property("gain-control", false);
            mine.push(clean);
        }
        out.extend([make("audioconvert")?, make("audioresample")?, speaker]);
        let heard = gst_app::AppSink::builder().caps(&pcm()).sync(false).max_buffers(50).drop(true).build();
        heard.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    if let Some(map) = sample.buffer().and_then(|b| b.map_readable().ok()) {
                        let sound: Vec<i16> = map.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
                        on_voice(&sound);
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        mine.push(heard.upcast());
        link(&pipeline, &out)?;
        link(&pipeline, &mine)?;
        let is_open = Arc::new(AtomicBool::new(false));
        if let Some(bus) = pipeline.bus() {
            let (is_open, all) = (Arc::clone(&is_open), pipeline.downgrade());
            bus.set_sync_handler(move |_, m| {
                match m.view() {
                    gst::MessageView::Error(e) => {
                        log::info!("call sound: {} stopped: {}", e.src().map(|s| s.name().to_string()).unwrap_or_default(), e.error());
                        if is_open.swap(false, Ordering::AcqRel) {
                            on_trouble();
                        }
                    }
                    // A device knows its delay only once it runs. Without it the echo is not looked for at all.
                    gst::MessageView::Latency(_) => {
                        if let Some(all) = all.upgrade() {
                            all.call_async(|all| _ = all.recalculate_latency());
                        }
                    }
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });
        }
        // From here on it is closed properly whatever happens.
        let voice = Voice { pipeline, input: VoiceInput { to: input, times: Arc::default() } };
        let starts = voice.pipeline.set_state(gst::State::Playing).is_ok();
        // Speakers count as open once they have something to play.
        voice.input.play(&[0; RATE as usize / 10]);
        let runs = starts
            && voice.pipeline.state(gst::ClockTime::try_from(OPENS).ok()).1 == gst::State::Playing;
        if !runs {
            return Err("the microphone or the speakers did not open".into());
        }
        is_open.store(true, Ordering::Release);
        Ok(voice)
    }

    pub fn input(&self) -> VoiceInput {
        self.input.clone()
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// The sound server's own element, which can be told a device and that this is a call; else what GStreamer finds.
fn device(server: &str, any: &str, name: Option<&str>) -> Result<gst::Element, String> {
    let Ok(e) = make(server) else { return make(any) };
    e.set_property("device", name);
    e.set_property("client-name", "Conduit");
    e.set_property("buffer-time", 60_000i64);
    e.set_property("latency-time", 10_000i64);
    // A headset then gives its microphone, and desktops that lower music during calls do.
    e.set_property("stream-properties", gst::Structure::builder("call").field("media.role", "phone").build());
    Ok(e)
}

// ---- The file ----------------------------------------------------------------------------------------------------

/// The file of one recorded call: Opus in Ogg, written a piece at a time, so that a crash or an empty battery in the
/// middle of a call loses only its last second.
pub struct Recorder {
    path: PathBuf,
    pipeline: gst::Pipeline,
    input: gst_app::AppSrc,
    samples: AtomicU64,
    has_sound: AtomicBool,
    has_failed: Arc<AtomicBool>,
}

/// What there is to say about a recording that ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Take {
    pub path: PathBuf,
    /// Something was to be heard, and nothing went wrong while it was written.
    pub is_good: bool,
}

pub const EXTENSION: &str = "ogg";

impl Recorder {
    pub fn open(path: &Path) -> Result<Recorder, String> {
        start()?;
        let pipeline = gst::Pipeline::new();
        let input = gst_app::AppSrc::builder().caps(&pcm()).format(gst::Format::Time).block(false).max_bytes(0).build();
        let voice = make("opusenc")?;
        voice.set_property("bitrate", 64_000i32);
        let pages = make("oggmux")?;
        let file = make("filesink")?;
        file.set_property("location", path.to_str().ok_or("this folder's name can't be used")?);
        // Straight to the disk's side of things: what this app holds is lost with it.
        file.set_property_from_str("buffer-mode", "unbuffered");
        for (name, value) in [("sync", false), ("async", false)] {
            file.set_property(name, value);
        }
        link(&pipeline, &[input.clone().upcast(), make("audioconvert")?, voice, pages, file])?;
        let has_failed = Arc::new(AtomicBool::new(false));
        if let Some(bus) = pipeline.bus() {
            let has_failed = Arc::clone(&has_failed);
            // Only the end is waited for.
            bus.set_sync_handler(move |_, m| match m.view() {
                gst::MessageView::Error(_) => {
                    has_failed.store(true, Ordering::Release);
                    gst::BusSyncReply::Pass
                }
                gst::MessageView::Eos(_) => gst::BusSyncReply::Pass,
                _ => gst::BusSyncReply::Drop,
            });
        }
        let r = Recorder { path: path.to_owned(), pipeline, input, samples: AtomicU64::new(0), has_sound: AtomicBool::new(false), has_failed };
        r.pipeline.set_state(gst::State::Playing).map_err(|_| "the file could not be opened".to_owned())?;
        Ok(r)
    }

    /// Any thread, never blocks. One thread at a time, or the pieces change places.
    pub fn add(&self, samples: &[i16]) {
        if samples.is_empty() || self.has_failed.load(Ordering::Acquire) {
            return;
        }
        if samples.iter().any(|s| *s != 0) {
            self.has_sound.store(true, Ordering::Relaxed);
        }
        let n = samples.len() as u64;
        let time = |samples: u64| gst::ClockTime::from_nseconds(samples * 1_000_000_000 / u64::from(RATE));
        let at = self.samples.fetch_add(n, Ordering::Relaxed);
        let mut buffer = bytes(samples);
        if let Some(b) = buffer.get_mut() {
            b.set_pts(time(at));
            b.set_duration(time(at + n) - time(at));
        }
        // A disk that takes nothing for 20 s won't any more.
        if self.input.current_level_bytes() > u64::from(RATE) * 40 || self.input.push_buffer(buffer).is_err() {
            self.has_failed.store(true, Ordering::Release);
        }
    }

    pub fn is_silent(&self) -> bool {
        !self.has_sound.load(Ordering::Relaxed)
    }

    /// Closes the file. One with nothing in it is removed.
    pub fn finish(&self) -> Take {
        let _ = self.input.end_of_stream();
        if let Some(bus) = self.pipeline.bus() {
            let _ = bus.timed_pop_filtered(gst::ClockTime::try_from(CLOSES).ok(), &[gst::MessageType::Eos, gst::MessageType::Error]);
        }
        let _ = self.pipeline.set_state(gst::State::Null);
        if self.is_silent() {
            let _ = std::fs::remove_file(&self.path);
        }
        Take { path: self.path.clone(), is_good: !self.is_silent() && !self.has_failed.load(Ordering::Acquire) }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

// ---- What there is to choose from --------------------------------------------------------------------------------

/// All devices for one direction, and the one the system uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub all: Vec<Device>,
    pub usual: Option<Device>,
}

/// Follows what is plugged in, for as long as it is kept.
pub struct DeviceList(gst::DeviceProvider);

impl DeviceList {
    /// `on_change` comes on a thread of GStreamer's. `None`: there is no sound server to ask.
    pub fn open(on_change: impl Fn() + Send + Sync + 'static) -> Option<DeviceList> {
        start().ok()?;
        let provider = gst::DeviceProviderFactory::by_name("pulsedeviceprovider")?;
        // It only ever says that a device came, went or changed.
        provider.bus().set_sync_handler(move |_, _| {
            on_change();
            gst::BusSyncReply::Drop
        });
        provider.start().ok()?;
        Some(DeviceList(provider))
    }

    /// (microphones, speakers)
    pub fn read(&self) -> (Listed, Listed) {
        let (mut microphones, mut speakers) = (Listed::default(), Listed::default());
        for d in self.0.devices() {
            let class = d.device_class();
            let list = match class.as_str() {
                "Audio/Source" => &mut microphones,
                "Audio/Sink" => &mut speakers,
                _ => continue,
            };
            let facts = d.properties();
            let is = |key: &str, value: &str| facts.as_ref().and_then(|s| s.get::<String>(key).ok()).is_some_and(|v| v == value);
            let Some(id) = d.create_element(None).ok().and_then(|e| e.property::<Option<String>>("device")) else { continue };
            // What the speakers play, which is no microphone.
            if is("device.class", "monitor") || id.ends_with(".monitor") {
                continue;
            }
            let found = Device { id, name: d.display_name().to_string() };
            if facts.as_ref().and_then(|s| s.get::<bool>("is-default").ok()) == Some(true) {
                list.usual = Some(found.clone());
            }
            list.all.push(found);
        }
        (microphones, speakers)
    }
}

impl Drop for DeviceList {
    fn drop(&mut self) {
        self.0.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, from: usize) -> Vec<i16> {
        (from..from + n).map(|i| (8000.0 * (i as f64 * 0.06).sin()) as i16).collect()
    }

    fn has(names: &[&str]) -> bool {
        start().is_ok() && names.iter().all(|n| gst::ElementFactory::find(n).is_some())
    }

    #[test]
    fn the_other_side_plays_without_gaps_however_it_comes() {
        let ms = Duration::from_millis;
        let mut t = Timeline::default();
        assert_eq!(t.place(ms(5), ms(20)), Some((ms(0), false)));
        // Early, late by less than what is in hand: right after the one before.
        assert_eq!(t.place(ms(6), ms(20)), Some((ms(20), false)));
        assert_eq!(t.place(ms(95), ms(20)), Some((ms(40), false)));
        // Nothing came for too long: from now on, and that is a gap.
        assert_eq!(t.place(ms(400), ms(20)), Some((ms(400), true)));
        // What had waited comes all at once: the call doesn't stay behind by all of it.
        let kept = (0..20).filter_map(|_| t.place(ms(401), ms(20))).count();
        assert_eq!(kept, 6);
        assert_eq!(t.place(ms(425), ms(20)), Some((ms(540), false)));
    }

    /// No sound device is touched: a test tone is the microphone, and the speakers are a `fakesink`.
    #[test]
    fn both_ways_with_and_without_devices() {
        if !has(&["audiotestsrc", "fakesink", "audioconvert", "audioresample"]) {
            return eprintln!("skipped: no GStreamer");
        }
        let microphone = make("audiotestsrc").unwrap();
        microphone.set_property("is-live", true);
        microphone.set_property_from_str("wave", "white-noise");
        let speaker = make("fakesink").unwrap();
        speaker.set_property("sync", true);
        let (mine, other) = (Arc::new(Mutex::new((0, false))), Arc::new(Mutex::new(0)));
        let count = Arc::clone(&other);
        speaker.static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            if let Some(b) = info.buffer().and_then(|b| b.map_readable().ok()) {
                *count.lock().unwrap() += b.iter().filter(|b| **b != 0).count();
            }
            gst::PadProbeReturn::Ok
        });
        let count = Arc::clone(&mine);
        let voice = Voice::between(
            microphone,
            speaker,
            move |s| {
                let mut m = count.lock().unwrap();
                m.0 += s.len();
                m.1 |= s.iter().any(|s| *s != 0);
            },
            || panic!("no trouble here"),
        )
        .expect("opens");
        let input = voice.input();
        for k in 0..40 {
            input.play(&tone(960, k * 960));
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
        drop(voice);
        let (n, has_sound) = *mine.lock().unwrap();
        assert!(n > 24_000 && has_sound, "the microphone gave {n}");
        let n = *other.lock().unwrap();
        assert!(n > 48_000, "the speakers got {n}");
        // One that can't be opened says so, and does not hang.
        let broken = make("filesrc").unwrap();
        broken.set_property("location", "/nonexistent");
        assert!(Voice::between(broken, make("fakesink").unwrap(), |_| {}, || {}).is_err());
    }

    #[test]
    fn a_recording_can_be_played_also_when_it_was_cut_off() {
        if !has(&["opusenc", "oggmux", "oggdemux", "opusdec", "filesink"]) {
            return eprintln!("skipped: no GStreamer");
        }
        let dir = std::env::temp_dir().join(format!("conduit-call-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let seconds = |path: &Path| {
            let line = format!("filesrc location={} ! oggdemux ! opusdec ! audio/x-raw,format=S16LE,channels=1,rate=48000 ! fakesink name=end sync=false", path.display());
            let p = gst::parse::launch(&line).unwrap().downcast::<gst::Pipeline>().unwrap();
            let n = Arc::new(AtomicU64::new(0));
            let count = Arc::clone(&n);
            p.by_name("end").unwrap().static_pad("sink").unwrap().add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                count.fetch_add(info.buffer().map_or(0, |b| b.size() as u64), Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            });
            p.set_state(gst::State::Playing).unwrap();
            let _ = p.bus().unwrap().timed_pop_filtered(gst::ClockTime::from_seconds(10), &[gst::MessageType::Eos, gst::MessageType::Error]);
            let _ = p.set_state(gst::State::Null);
            n.load(Ordering::Relaxed) as f64 / 96_000.0
        };
        let whole = dir.join("whole.ogg");
        let r = Recorder::open(&whole).unwrap();
        (0..300).for_each(|k| r.add(&tone(960, k * 960)));
        assert_eq!(r.finish(), Take { path: whole.clone(), is_good: true });
        let s = seconds(&whole);
        assert!((5.9..6.1).contains(&s), "{s}");
        // The app is killed: nobody finishes this one.
        let cut = dir.join("cut.ogg");
        let r = Recorder::open(&cut).unwrap();
        (0..300).for_each(|k| r.add(&tone(960, k * 960)));
        std::thread::sleep(Duration::from_millis(700));
        let copy = dir.join("copy.ogg");
        std::fs::copy(&cut, &copy).unwrap();
        let s = seconds(&copy);
        assert!(s > 4.5, "{s}");
        drop(r);
        // Nothing was to be heard: no file.
        let silent = dir.join("silent.ogg");
        let r = Recorder::open(&silent).unwrap();
        r.add(&[0; 9600]);
        assert!(r.is_silent() && !r.finish().is_good && !silent.exists());
        assert!(Recorder::open(&dir.join("no/such/folder.ogg")).is_err_and(|e| !e.is_empty()));
        let _ = std::fs::remove_dir_all(dir);
    }
}
