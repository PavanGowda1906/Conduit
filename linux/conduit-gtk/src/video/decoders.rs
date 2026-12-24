//! Which decoder to use. Being installed is not enough (a VA driver may lack a profile, an NVIDIA
//! plugin may find no GPU), so a candidate must decode a tiny built-in clip first.
//!
//! Order: hardware on the GPU that drives the display (its pictures reach GTK without a copy),
//! then other hardware, then software. Candidates are tested in that order and only until one
//! works, so a laptop's second GPU is not woken up for nothing. All of this blocks: call it off
//! the main thread.

use super::{lock, Codec, DecoderChoice};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// Intel and AMD through VA-API: pictures are dmabufs.
    Va,
    /// NVIDIA: pictures are GL textures or main memory.
    Nvidia,
    /// Video hardware of ARM boards.
    V4l2,
    Software,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoder {
    pub element: String,
    pub api: Api,
    /// It runs on the GPU that drives the display.
    pub on_display_gpu: bool,
}

impl Decoder {
    pub fn hardware(&self) -> bool {
        self.api != Api::Software
    }
}

const NVIDIA: u32 = 0x10DE;

/// The parser every pipeline for `codec` starts with, and where it comes from.
pub fn parser(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264parse",
        Codec::H265 => "h265parse",
    }
}

pub fn caps(codec: Codec) -> gst::Caps {
    let name = match codec {
        Codec::H264 => "video/x-h264",
        Codec::H265 => "video/x-h265",
    };
    gst::Caps::builder(name).field("stream-format", "byte-stream").field("alignment", "au").build()
}

fn api_of(element: &str, codec: Codec) -> Option<Api> {
    let (tag, software): (&str, &[&str]) = match codec {
        Codec::H264 => ("h264", &["avdec_h264", "openh264dec"]),
        Codec::H265 => ("h265", &["avdec_h265", "libde265dec"]),
    };
    if software.contains(&element) {
        return Some(Api::Software);
    }
    let front = element.strip_suffix("dec")?;
    // Second devices carry their number: varenderD129h264dec, nvh264device1dec.
    if front.starts_with("va") && !front.starts_with("vaapi") && front.ends_with(tag) {
        return Some(Api::Va);
    }
    if front == format!("nv{tag}") || front.starts_with(&format!("nv{tag}device")) {
        return Some(Api::Nvidia);
    }
    (front == format!("v4l2sl{tag}") || front == format!("v4l2{tag}")).then_some(Api::V4l2)
}

fn read_id(path: PathBuf) -> Option<u32> {
    let text = std::fs::read_to_string(path).ok()?;
    u32::from_str_radix(text.trim().trim_start_matches("0x"), 16).ok()
}

/// The PCI device of the GPU with a connected display (the boot GPU breaks a tie), and its vendor.
fn display_gpu(drm: &Path) -> Option<(PathBuf, u32)> {
    let mut best: Option<(u32, PathBuf)> = None;
    let entries: Vec<_> = std::fs::read_dir(drm).ok()?.flatten().collect();
    let name = |e: &std::fs::DirEntry| e.file_name().to_string_lossy().into_owned();
    for card in &entries {
        let card_name = name(card);
        if !card_name.starts_with("card") || card_name.contains('-') {
            continue;
        }
        let connected = entries.iter().any(|c| {
            name(c).strip_prefix(&card_name).is_some_and(|r| r.starts_with('-'))
                && std::fs::read_to_string(c.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        });
        let device = card.path().join("device");
        let boot = std::fs::read_to_string(device.join("boot_vga")).is_ok_and(|s| s.trim() == "1");
        let score = u32::from(connected) * 2 + u32::from(boot);
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, std::fs::canonicalize(&device).unwrap_or(device)));
        }
    }
    let device = best?.1;
    let vendor = read_id(device.join("vendor")).unwrap_or(0);
    Some((device, vendor))
}

/// True when the VA element works on `gpu`.
fn va_device_is(element: &str, gpu: &Path) -> bool {
    let Ok(e) = gst::ElementFactory::make(element).build() else { return false };
    if e.find_property("device-path").is_none() {
        return false;
    }
    let node = e.property_value("device-path").get::<Option<String>>().ok().flatten();
    node.as_deref()
        .and_then(|n| Path::new(n).file_name())
        .and_then(|n| std::fs::canonicalize(Path::new("/sys/class/drm").join(n).join("device")).ok())
        .is_some_and(|d| d == gpu)
}

fn rank(d: &Decoder) -> u8 {
    match (d.api, d.on_display_gpu) {
        (Api::Software, _) => 3,
        (Api::V4l2, _) => 1,
        (_, true) => 0,
        // VA first: asking about it does not wake a second GPU.
        (Api::Va, false) => 1,
        (Api::Nvidia, false) => 2,
    }
}

/// Every installed decoder for `codec`, best first.
fn installed(codec: Codec) -> Vec<Decoder> {
    let gpu = display_gpu(Path::new("/sys/class/drm"));
    let mut out: Vec<Decoder> = gst::Registry::get()
        .features(gst::ElementFactory::static_type())
        .iter()
        .filter_map(|f| {
            let element = f.name().to_string();
            let api = api_of(&element, codec)?;
            let on_display_gpu = match (api, &gpu) {
                (Api::Va, Some((dev, _))) => va_device_is(&element, dev),
                (Api::Nvidia, Some((_, vendor))) => *vendor == NVIDIA && !element.contains("device"),
                (Api::V4l2, _) => true,
                _ => false,
            };
            Some(Decoder { element, api, on_display_gpu })
        })
        .collect();
    // avdec before the alternatives, then by name for a stable order.
    out.sort_by_key(|d| (rank(d), !d.element.starts_with("avdec"), d.element.clone()));
    out
}

/// The app is closing: no decoder is started any more.
static OVER: AtomicBool = AtomicBool::new(false);
/// Held while a decoder is tested.
static TESTING: Mutex<()> = Mutex::new(());

pub fn is_over() -> bool {
    OVER.load(Ordering::Acquire)
}

/// No more tests; waits for the one that runs (it takes milliseconds, three seconds at worst).
pub fn stop_testing() {
    OVER.store(true, Ordering::Release);
    drop(lock(&TESTING));
}

/// Decodes the built-in clip with `element`. Blocks for up to three seconds.
fn works(element: &str, codec: Codec) -> bool {
    let clip: &[u8] = match codec {
        Codec::H264 => include_bytes!("clips/probe.h264"),
        Codec::H265 => include_bytes!("clips/probe.h265"),
    };
    let _testing = lock(&TESTING);
    if is_over() {
        return false;
    }
    let make = |n: &str| gst::ElementFactory::make(n).build().ok();
    let run = || -> Option<bool> {
        let any = gst::Caps::builder(match codec {
            Codec::H264 => "video/x-h264",
            Codec::H265 => "video/x-h265",
        })
        .field("stream-format", "byte-stream")
        .build();
        let src = gst_app::AppSrc::builder().caps(&any).format(gst::Format::Bytes).build();
        let (parse, dec, sink) = (make(parser(codec))?, make(element)?, make("fakesink")?);
        sink.set_property("sync", false);
        sink.set_property("async", false);
        let count = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
        let seen = std::sync::Arc::clone(&count);
        sink.static_pad("sink")?.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        let pipeline = gst::Pipeline::new();
        let chain = [src.upcast_ref::<gst::Element>(), &parse, &dec, &sink];
        pipeline.add_many(chain).ok()?;
        gst::Element::link_many(chain).ok()?;
        let ok = pipeline.set_state(gst::State::Playing).is_ok()
            && src.push_buffer(gst::Buffer::from_slice(clip)).is_ok()
            && src.end_of_stream().is_ok()
            && pipeline
                .bus()?
                .timed_pop_filtered(gst::ClockTime::from_seconds(3), &[gst::MessageType::Eos, gst::MessageType::Error])
                .is_some_and(|m| m.type_() == gst::MessageType::Eos);
        let _ = pipeline.set_state(gst::State::Null);
        Some(ok && count.load(std::sync::atomic::Ordering::Relaxed) >= 3)
    };
    run().unwrap_or(false)
}

#[derive(Default)]
struct Cache {
    /// Test decode results of this run of the app.
    tested: HashMap<(String, Codec), bool>,
    /// Failures on real streams. Hardware that keeps failing is not picked again.
    failures: HashMap<String, u32>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

fn with_cache<T>(f: impl FnOnce(&mut Cache) -> T) -> T {
    f(lock(&CACHE).get_or_insert_with(Cache::default))
}

/// A hardware decoder failed on a real stream.
pub fn note_failure(element: &str) {
    with_cache(|c| *c.failures.entry(element.to_owned()).or_default() += 1);
}

fn usable(d: &Decoder, codec: Codec) -> bool {
    let key = (d.element.clone(), codec);
    let known = with_cache(|c| {
        if d.hardware() && c.failures.get(&d.element).copied().unwrap_or(0) >= 2 {
            return Some(false);
        }
        c.tested.get(&key).copied()
    });
    known.unwrap_or_else(|| {
        let ok = works(&d.element, codec);
        log::info!("video: {} {}", d.element, if ok { "works" } else { "failed its test decode" });
        with_cache(|c| c.tested.insert(key, ok));
        ok
    })
}

fn package_hint(codec: Codec) -> String {
    match codec {
        Codec::H264 => "No H.264 video decoder works here. Install the GStreamer libav plugin (gst-libav).",
        Codec::H265 => "No H.265 video decoder works here. Install the GStreamer libav plugin (gst-libav).",
    }
    .to_owned()
}

/// The decoder to use and, when that is hardware, the software one to fall back to.
pub fn choose(codec: Codec, choice: &DecoderChoice) -> Result<Vec<Decoder>, String> {
    gst::init().map_err(|_| "GStreamer could not start".to_owned())?;
    if gst::ElementFactory::find(parser(codec)).is_none() {
        return Err(format!("The GStreamer element {} is missing. Install gst-plugins-bad.", parser(codec)));
    }
    let mut all = installed(codec);
    match choice {
        DecoderChoice::Auto => {}
        DecoderChoice::Software => all.retain(|d| !d.hardware()),
        DecoderChoice::Element(e) => all.retain(|d| d.element == *e || !d.hardware()),
    }
    let first = all.iter().position(|d| usable(d, codec)).ok_or_else(|| package_hint(codec))?;
    let mut out = vec![all[first].clone()];
    if out[0].hardware() {
        out.extend(all[first + 1..].iter().find(|d| !d.hardware() && usable(d, codec)).cloned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_are_recognised() {
        for (e, api) in [
            ("vah264dec", Some(Api::Va)),
            ("varenderD129h264dec", Some(Api::Va)),
            ("vaapih264dec", None),
            ("nvh264dec", Some(Api::Nvidia)),
            ("nvh264device1dec", Some(Api::Nvidia)),
            ("nvh264enc", None),
            ("v4l2slh264dec", Some(Api::V4l2)),
            ("avdec_h264", Some(Api::Software)),
            ("avdec_h264_v4l2m2m", None),
            ("vah265dec", None),
            ("vulkanh264dec", None),
        ] {
            assert_eq!(api_of(e, Codec::H264), api, "{e}");
        }
        assert_eq!(api_of("vah265dec", Codec::H265), Some(Api::Va));
    }

    #[test]
    fn the_display_gpu_goes_first() {
        let d = |element: &str, api, on_display_gpu| Decoder { element: element.into(), api, on_display_gpu };
        let mut intel_laptop = [
            d("avdec_h264", Api::Software, false),
            d("nvh264dec", Api::Nvidia, false),
            d("vah264dec", Api::Va, true),
        ];
        intel_laptop.sort_by_key(rank);
        assert_eq!(intel_laptop.map(|d| d.element), ["vah264dec", "nvh264dec", "avdec_h264"]);
        assert!(rank(&d("nvh264dec", Api::Nvidia, true)) < rank(&d("vah264dec", Api::Va, false)));
    }

    #[test]
    fn display_gpu_from_sysfs() {
        let root = std::env::temp_dir().join(format!("conduit-drm-{}", std::process::id()));
        let write = |p: &str, s: &str| {
            let p = root.join(p);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
            std::fs::write(p, s).expect("write");
        };
        write("card1/device/vendor", "0x8086\n");
        write("card1/device/boot_vga", "1\n");
        write("card1-eDP-1/status", "disconnected\n");
        write("card2/device/vendor", "0x10de\n");
        write("card2/device/boot_vga", "0\n");
        write("card2-HDMI-A-1/status", "connected\n");
        let vendor = |r: &Path| display_gpu(r).map(|g| g.1);
        assert_eq!(vendor(&root), Some(0x10DE), "the connected one wins over the boot GPU");
        write("card1-eDP-1/status", "connected\n");
        assert_eq!(vendor(&root), Some(0x8086), "the boot GPU breaks the tie");
        assert_eq!(display_gpu(&root.join("none")), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_element_is_not_usable() {
        if gst::init().is_ok() {
            assert!(!works("conduit-no-such-element", Codec::H264));
        }
    }
}
