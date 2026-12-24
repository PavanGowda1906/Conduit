//! Measurements and end-to-end checks with a real decoder and a real GL renderer. Ignored by
//! default: they need GStreamer's x264enc and a display server (GTK takes its GL context from it).
//! No window is ever created; pictures are rendered off screen.
//!
//! ```sh
//! cargo test --manifest-path linux/Cargo.toml -p conduit-gtk video::bench::checks -- --ignored --nocapture
//! cargo test --release --manifest-path linux/Cargo.toml -p conduit-gtk video::bench::old_and_new -- \
//!     --ignored --nocapture
//! ```
//!
//! One at a time: GTK belongs to the first thread that uses it, and each test has its own.

use super::*;
use gtk::prelude::*;
use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gtk::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Encodes `source` (a `gst-launch` fragment ending in raw video) with x264 into access units.
fn encode(source: &str, kbit: u32, gop: u32) -> Vec<AccessUnit> {
    collect(&format!(
        "{source} ! videoconvert ! video/x-raw,format=I420,colorimetry=bt709 ! x264enc tune=zerolatency \
         speed-preset=veryfast bitrate={kbit} key-int-max={gop} bframes=0 byte-stream=true sliced-threads=false ! \
         video/x-h264,profile=baseline,stream-format=byte-stream,alignment=au ! appsink name=out sync=false"
    ))
}

fn collect(text: &str) -> Vec<AccessUnit> {
    gst::init().expect("gst");
    let p = gst::parse::launch(text).expect("encoder").downcast::<gst::Pipeline>().expect("pipeline");
    let out = p.by_name("out").expect("out").downcast::<gst_app::AppSink>().expect("sink");
    p.set_state(gst::State::Playing).expect("play");
    let mut units = Vec::new();
    while let Ok(s) = out.pull_sample() {
        let b = s.buffer().expect("buffer");
        units.push(AccessUnit {
            data: b.map_readable().expect("map").to_vec(),
            pts_us: b.pts().map_or(0, |t| t.useconds()),
            keyframe: !b.flags().contains(gst::BufferFlags::DELTA_UNIT),
            config: false,
            rotation: 0,
        });
    }
    p.set_state(gst::State::Null).expect("stop");
    units
}

fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("stat");
    let after = stat.rsplit(')').next().expect("fields");
    let f: Vec<&str> = after.split_whitespace().collect();
    let ticks: f64 = f[11].parse::<f64>().expect("utime") + f[12].parse::<f64>().expect("stime");
    ticks / 100.0
}

/// Runs the main loop for `d`.
fn spin(d: Duration) {
    let until = Instant::now() + d;
    let ctx = glib::MainContext::default();
    let timer = glib::timeout_add_local(Duration::from_millis(2), || glib::ControlFlow::Continue);
    while Instant::now() < until {
        ctx.iteration(true);
    }
    timer.remove();
}

/// Draws a paintable off screen whenever it changes, as a window of `w` x `h` pixels would.
struct Stage {
    renderer: gsk::Renderer,
    drawn: Rc<Cell<u32>>,
    draw_time: Rc<Cell<Duration>>,
}

impl Stage {
    fn new() -> Stage {
        let renderer: gsk::Renderer = gsk::GLRenderer::new().upcast();
        renderer.realize(None::<&gdk::Surface>).expect("GL");
        Stage { renderer, drawn: Rc::default(), draw_time: Rc::default() }
    }

    fn node(p: &gdk::Paintable, w: f32, h: f32) -> Option<gsk::RenderNode> {
        let s = gtk::Snapshot::new();
        p.snapshot(s.upcast_ref::<gdk::Snapshot>(), f64::from(w), f64::from(h));
        s.to_node()
    }

    fn draw(renderer: &gsk::Renderer, p: &gdk::Paintable, w: f32, h: f32) -> Option<gdk::Texture> {
        Some(renderer.render_texture(Stage::node(p, w, h)?, Some(&graphene::Rect::new(0.0, 0.0, w, h))))
    }

    fn follow(&self, p: &gdk::Paintable, w: f32, h: f32) {
        let (r, n, t) = (self.renderer.clone(), Rc::clone(&self.drawn), Rc::clone(&self.draw_time));
        p.connect_invalidate_contents(move |p| {
            let t0 = Instant::now();
            if Stage::draw(&r, p, w, h).is_some() {
                n.set(n.get() + 1);
                t.set(t.get() + t0.elapsed());
            }
        });
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.renderer.unrealize();
    }
}

/// Feeds `units` at `fps` from a thread, like the tunnel's pump.
fn feeder(units: Vec<AccessUnit>, fps: u32, push: impl Fn(AccessUnit) + Send + 'static) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let t0 = Instant::now();
        for (i, u) in units.into_iter().enumerate() {
            let due = t0 + Duration::from_secs_f64(i as f64 / f64::from(fps));
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            push(u);
        }
    })
}

/// The viewer's previous path, kept only to compare against: CPU decode, CPU colour conversion,
/// CPU rotation copy, one full-size texture upload per picture.
mod previous {
    use super::*;

    /// Turns packed RGBA rows upright into a new buffer.
    fn rotate(src: &[u8], w: usize, h: usize, stride: usize, rotation: u16) -> (Vec<u8>, usize, usize) {
        let mut out = Vec::with_capacity(w * h * 4);
        let px = |x: usize, y: usize| &src[y * stride + x * 4..y * stride + x * 4 + 4];
        match rotation {
            0 => (0..h).for_each(|y| out.extend_from_slice(&src[y * stride..y * stride + w * 4])),
            90 => (0..w).for_each(|x| (0..h).rev().for_each(|y| out.extend_from_slice(px(x, y)))),
            180 => (0..h).rev().for_each(|y| (0..w).rev().for_each(|x| out.extend_from_slice(px(x, y)))),
            _ => (0..w).rev().for_each(|x| (0..h).for_each(|y| out.extend_from_slice(px(x, y)))),
        }
        if rotation % 180 == 90 { (out, h, w) } else { (out, w, h) }
    }

    pub struct Old {
        pub src: gst_app::AppSrc,
        pub pipeline: gst::Pipeline,
        /// Sum and count of push -> picture ready.
        pub latency: Arc<Mutex<(Duration, u32)>>,
        pub pushed: Arc<Mutex<std::collections::VecDeque<(u64, Instant)>>>,
    }

    pub fn start(rotation: u16, show: async_channel::Sender<(Vec<u8>, usize, usize)>) -> Old {
        let p = gst::parse::launch(
            "appsrc name=in is-live=true format=time caps=video/x-h264,stream-format=byte-stream,alignment=au ! \
             h264parse ! avdec_h264 thread-type=slice ! videoconvert ! video/x-raw,format=RGBA ! \
             appsink name=out sync=false max-buffers=2 drop=true",
        )
        .expect("pipeline")
        .downcast::<gst::Pipeline>()
        .expect("pipeline");
        let latency = Arc::new(Mutex::new((Duration::ZERO, 0)));
        let pushed: Arc<Mutex<std::collections::VecDeque<(u64, Instant)>>> = Arc::default();
        let out = p.by_name("out").expect("out").downcast::<gst_app::AppSink>().expect("sink");
        let (l, q) = (Arc::clone(&latency), Arc::clone(&pushed));
        out.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |s| {
                    let s = s.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let info = gst_video::VideoInfo::from_caps(s.caps().expect("caps")).expect("info");
                    let b = s.buffer().expect("buffer");
                    let map = b.map_readable().expect("map");
                    let picture = rotate(
                        &map,
                        info.width() as usize,
                        info.height() as usize,
                        info.stride()[0] as usize,
                        rotation,
                    );
                    let pts = b.pts().map_or(0, |t| t.useconds());
                    let mut q = q.lock().expect("q");
                    while let Some((p, at)) = q.pop_front() {
                        if p == pts {
                            let mut l = l.lock().expect("l");
                            l.0 += at.elapsed();
                            l.1 += 1;
                            break;
                        }
                    }
                    let _ = show.force_send(picture);
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        p.set_state(gst::State::Playing).expect("play");
        let src = p.by_name("in").expect("in").downcast::<gst_app::AppSrc>().expect("src");
        Old { src, pipeline: p, latency, pushed }
    }
}

/// Push of a lone picture until its scaled pixels are in main memory (forces the GPU to finish).
fn new_to_pixels(units: &[AccessUnit], options: Options) -> f64 {
    let stage = Stage::new();
    let (p, _) = ready(options, units);
    p.reset(Codec::H264, false);
    let paintable = p.paintable();
    let shown = Rc::new(Cell::new(false));
    let s = Rc::clone(&shown);
    paintable.connect_invalidate_contents(move |_| s.set(true));
    let mut total = Duration::ZERO;
    for u in units.iter().take(60) {
        spin(Duration::from_millis(20));
        shown.set(false);
        let t0 = Instant::now();
        p.input().push(u.clone());
        while !shown.get() && t0.elapsed() < Duration::from_secs(1) {
            glib::MainContext::default().iteration(false);
        }
        let t = Stage::draw(&stage.renderer, &paintable, VIEW.0, VIEW.1).expect("drawn");
        cell(&t, 1, 1, 0, 0);
        total += t0.elapsed();
    }
    total.as_secs_f64() * 1000.0 / 60.0
}

fn old_to_pixels(units: &[AccessUnit]) -> f64 {
    let stage = Stage::new();
    let (tx, rx) = async_channel::bounded::<(Vec<u8>, usize, usize)>(1);
    let old = previous::start(0, tx);
    let mut total = Duration::ZERO;
    for u in units.iter().take(60) {
        std::thread::sleep(Duration::from_millis(20));
        let t0 = Instant::now();
        let mut b = gst::Buffer::from_mut_slice(u.data.clone());
        b.get_mut().expect("b").set_pts(gst::ClockTime::from_useconds(u.pts_us));
        // Marked complete, like in the new path: this compares decoding and drawing only.
        b.get_mut().expect("b").set_flags(gst::BufferFlags::MARKER);
        old.src.push_buffer(b).expect("push");
        let (pixels, w, h) = rx.recv_blocking().expect("picture");
        let bytes = glib::Bytes::from_owned(pixels);
        let tex = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w * 4);
        let t = Stage::draw(&stage.renderer, tex.upcast_ref(), VIEW.0, VIEW.1).expect("drawn");
        cell(&t, 1, 1, 0, 0);
        total += t0.elapsed();
    }
    old.pipeline.set_state(gst::State::Null).expect("stop");
    total.as_secs_f64() * 1000.0 / 60.0
}

struct Outcome {
    cpu: f64,
    latency_ms: f64,
    drawn_fps: f64,
    draw_ms: f64,
}

const VIEW: (f32, f32) = (540.0, 1200.0);

fn run_old(units: &[AccessUnit], fps: u32) -> Outcome {
    let stage = Stage::new();
    let (tx, rx) = async_channel::bounded::<(Vec<u8>, usize, usize)>(1);
    let old = previous::start(0, tx);
    let (r, n, t) = (stage.renderer.clone(), Rc::clone(&stage.drawn), Rc::clone(&stage.draw_time));
    glib::spawn_future_local(async move {
        while let Ok((pixels, w, h)) = rx.recv().await {
            let t0 = Instant::now();
            let bytes = glib::Bytes::from_owned(pixels);
            let tex = gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, w * 4);
            Stage::draw(&r, tex.upcast_ref(), VIEW.0, VIEW.1);
            n.set(n.get() + 1);
            t.set(t.get() + t0.elapsed());
        }
    });
    let secs = units.len() as f64 / f64::from(fps);
    let cpu0 = cpu_seconds();
    let (src, q) = (old.src.clone(), Arc::clone(&old.pushed));
    let th = feeder(units.to_vec(), fps, move |u| {
        q.lock().expect("q").push_back((u.pts_us, Instant::now()));
        let mut b = gst::Buffer::from_mut_slice(u.data);
        b.get_mut().expect("b").set_pts(gst::ClockTime::from_useconds(u.pts_us));
        let _ = src.push_buffer(b);
    });
    spin(Duration::from_secs_f64(secs + 0.1));
    let cpu = cpu_seconds() - cpu0;
    th.join().expect("feeder");
    old.pipeline.set_state(gst::State::Null).expect("stop");
    let l = old.latency.lock().expect("l");
    outcome(&stage, cpu / secs, secs, l.0.as_secs_f64() * 1000.0 / f64::from(l.1.max(1)))
}

fn outcome(stage: &Stage, cpu: f64, secs: f64, latency_ms: f64) -> Outcome {
    let n = stage.drawn.get();
    Outcome {
        cpu,
        latency_ms,
        drawn_fps: f64::from(n) / secs,
        draw_ms: stage.draw_time.get().as_secs_f64() * 1000.0 / f64::from(n.max(1)),
    }
}

/// A pipeline that already decodes (its start-up is not part of the measurement).
fn ready(options: Options, units: &[AccessUnit]) -> (Pipeline, Rc<RefCell<Vec<Event>>>) {
    let events: Rc<RefCell<Vec<Event>>> = Rc::default();
    let log = Rc::clone(&events);
    let p = Pipeline::new(Codec::H264, options, move |e| log.borrow_mut().push(e));
    p.input().push(units[0].clone());
    for _ in 0..100 {
        spin(Duration::from_millis(50));
        if p.format().is_some() {
            break;
        }
    }
    assert!(p.format().is_some(), "no picture: {:?}", events.borrow());
    (p, events)
}

fn run_new(units: &[AccessUnit], fps: u32, options: Options) -> (Outcome, Stats) {
    let stage = Stage::new();
    let (p, _) = ready(options, units);
    stage.follow(&p.paintable(), VIEW.0, VIEW.1);
    p.reset(Codec::H264, false);
    let secs = units.len() as f64 / f64::from(fps);
    let input = p.input();
    let cpu0 = cpu_seconds();
    let th = feeder(units.to_vec(), fps, move |u| input.push(u));
    spin(Duration::from_secs_f64(secs * 0.5));
    let _ = p.stats();
    spin(Duration::from_secs_f64(secs * 0.4));
    let stats = p.stats();
    spin(Duration::from_secs_f64(secs * 0.1 + 0.1));
    let cpu = cpu_seconds() - cpu0;
    th.join().expect("feeder");
    (outcome(&stage, cpu / secs, secs, f64::from(stats.decode_ms)), stats)
}

#[test]
#[ignore = "measurement: needs x264enc and a display server"]
fn old_and_new_path() {
    gtk::init().expect("display");
    println!("1080x2400 H.264 drawn at 540x1200, 5 s per run; CPU is this process, 100% = one core");
    println!("{:<34}{:>8}{:>12}{:>10}{:>9}", "path", "CPU", "decode ms", "draw ms", "drawn/s");
    for (fps, mbit) in [(60u32, 16_000u32), (120, 32_000)] {
        let n = fps * 5;
        let source = format!(
            "videotestsrc num-buffers={n} pattern=smpte horizontal-speed=6 ! \
             video/x-raw,width=1080,height=2400,framerate={fps}/1 ! timeoverlay font-desc=\"Sans 60\""
        );
        let units = encode(&source, mbit, fps);
        let kbit = units.iter().map(|u| u.data.len()).sum::<usize>() * 8 / 5 / 1000;
        println!("-- {fps} fps, {kbit} kbit/s");
        let row = |name: &str, o: &Outcome| {
            println!(
                "{name:<34}{:>7.0}%{:>12.1}{:>10.2}{:>9.0}",
                o.cpu * 100.0,
                o.latency_ms,
                o.draw_ms,
                o.drawn_fps
            );
        };
        row("previous (avdec, CPU, upload)", &run_old(&units, fps));
        if fps == 60 {
            println!("push to scaled pixels, one picture at a time, ms:");
            println!("  previous {:.1}", old_to_pixels(&units));
            println!("  new, automatic {:.1}", new_to_pixels(&units, Options::default()));
            let software = Options { decoder: DecoderChoice::Software, memory_only: false };
            println!("  new, software {:.1}", new_to_pixels(&units, software));
        }
        for (name, options) in [
            ("new, automatic", Options::default()),
            ("new, software decoder", Options { decoder: DecoderChoice::Software, memory_only: false }),
            ("new, nvh264dec", Options { decoder: DecoderChoice::Element("nvh264dec".into()), memory_only: false }),
            ("new, software, memory sink", Options { decoder: DecoderChoice::Software, memory_only: true }),
        ] {
            let (o, s) = run_new(&units, fps, options);
            row(&format!("{name} [{}{}]", s.decoder, if s.zero_copy { ", GPU" } else { "" }), &o);
        }
    }
}

/// Average colour of the middle of a cell of a `cols` x `rows` grid, as RGB.
fn cell(t: &gdk::Texture, cols: i32, rows: i32, c: i32, r: i32) -> [u8; 3] {
    let (w, h) = (t.width(), t.height());
    let stride = w as usize * 4;
    let mut px = vec![0u8; stride * h as usize];
    t.download(&mut px, stride);
    let (x, y) = ((2 * c + 1) * w / (2 * cols), (2 * r + 1) * h / (2 * rows));
    let i = y as usize * stride + x as usize * 4;
    [px[i + 2], px[i + 1], px[i]]
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: i32) -> bool {
    a.iter().zip(b).all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() <= tolerance)
}

/// A 640x1280 picture of four colour quarters: dark red, dark green / dark blue, mid grey.
fn quarters() -> Vec<AccessUnit> {
    encode(&quarters_source(), 4_000, 6)
}

fn quarters_source() -> String {
    let q = |colour: &str, x: i32, y: i32| {
        format!(
            "videotestsrc num-buffers=12 pattern=solid-color foreground-color=0x{colour} ! \
             video/x-raw,format=BGRA,width=320,height=640,framerate=30/1 ! c.sink_{} ",
            x + 2 * y
        )
    };
    let mix = "compositor name=c sink_0::xpos=0 sink_0::ypos=0 sink_1::xpos=320 sink_1::ypos=0 \
               sink_2::xpos=0 sink_2::ypos=640 sink_3::xpos=320 sink_3::ypos=640";
    let inputs = [q("ff601818", 0, 0), q("ff186018", 1, 0), q("ff181860", 0, 1), q("ff808080", 1, 1)].concat();
    format!("{inputs} {mix}")
}

const COLOURS: [[u8; 3]; 4] = [[0x60, 0x18, 0x18], [0x18, 0x60, 0x18], [0x18, 0x18, 0x60], [0x80, 0x80, 0x80]];

fn colours_rotation_and_resize_are_right_on_every_path() {
    let units = quarters();
    let element = |e: &str| DecoderChoice::Element(e.to_owned());
    for (decoder, memory_only) in [
        (DecoderChoice::Auto, false),
        (element("nvh264dec"), false),
        (DecoderChoice::Software, false),
        (DecoderChoice::Software, true),
    ] {
        let (p, events) = ready(Options { decoder, memory_only }, &units);
        let name = format!("{} memory_only={memory_only}", p.stats().decoder);
        // Clockwise: where the upright picture's four quarters come from.
        for (rotation, order) in [(0u16, [0, 1, 2, 3]), (90, [2, 0, 3, 1]), (180, [3, 2, 1, 0]), (270, [1, 3, 0, 2])] {
            for u in &units {
                p.input().push(AccessUnit { rotation, ..u.clone() });
                spin(Duration::from_millis(10));
            }
            spin(Duration::from_millis(120));
            let f = p.format().expect("format");
            assert_eq!((f.width, f.height, f.rotation), (640, 1280, rotation), "{name}");
            let t = p.snapshot().expect("snapshot");
            assert_eq!((t.width() as u32, t.height() as u32), f.upright(), "{name}");
            let paintable = p.paintable();
            assert_eq!((paintable.intrinsic_width(), paintable.intrinsic_height()), (t.width(), t.height()));
            for (i, &from) in order.iter().enumerate() {
                let got = cell(&t, 2, 2, i as i32 % 2, i as i32 / 2);
                assert!(close(got, COLOURS[from], 5), "{name} rotated {rotation}: quarter {i} is {got:?}");
            }
        }
        // The phone turns: another size in the same stream, no restart.
        let wide = encode(
            "videotestsrc num-buffers=8 pattern=solid-color foreground-color=0xff808080 ! \
             video/x-raw,width=1280,height=720,framerate=30/1",
            2_000,
            8,
        );
        for u in &wide {
            p.input().push(u.clone());
            spin(Duration::from_millis(10));
        }
        spin(Duration::from_millis(150));
        assert_eq!(p.format().map(|f| f.upright()), Some((1280, 720)), "{name}");
        let t = p.snapshot().expect("snapshot");
        assert!(close(cell(&t, 1, 1, 0, 0), [0x80; 3], 4), "{name}");
        assert!(!events.borrow().iter().any(|e| matches!(e, Event::Failed(_))), "{name}: {:?}", events.borrow());
        println!("ok: {name}, {:?}", p.stats());
    }
}

/// Each picture is out before the next one goes in.
fn no_decoder_holds_pictures_back() {
    let units = quarters();
    for decoder in [DecoderChoice::Auto, DecoderChoice::Element("nvh264dec".into()), DecoderChoice::Software] {
        let (p, _) = ready(Options { decoder, memory_only: false }, &units);
        let shown = Rc::new(Cell::new(0u32));
        let n = Rc::clone(&shown);
        p.paintable().connect_invalidate_contents(move |_| n.set(n.get() + 1));
        spin(Duration::from_millis(100));
        for (i, u) in units.iter().enumerate() {
            shown.set(0);
            p.input().push(u.clone());
            spin(Duration::from_millis(60));
            assert!(shown.get() >= 1, "{}: picture {i} did not come out", p.stats().decoder);
        }
        println!("ok: {}", p.stats().decoder);
    }
}

/// Garbage in the middle of a stream: a keyframe is asked for and the picture comes back.
fn recovers_from_a_damaged_stream() {
    let units = quarters();
    let (p, events) = ready(Options::default(), &units);
    events.borrow_mut().clear();
    for u in units.iter().skip(1) {
        let mut bad = u.clone();
        let len = bad.data.len();
        bad.keyframe = false;
        for b in bad.data.iter_mut().skip(6.min(len)) {
            *b = b.wrapping_mul(31).wrapping_add(7);
        }
        p.input().push(bad);
        spin(Duration::from_millis(15));
    }
    p.reset(Codec::H264, true);
    assert!(p.snapshot().is_none() || p.format().is_some());
    p.input().push(units[1].clone());
    spin(Duration::from_millis(50));
    assert!(events.borrow().contains(&Event::NeedKeyframe), "{:?}", events.borrow());
    for u in &units {
        p.input().push(u.clone());
        spin(Duration::from_millis(15));
    }
    spin(Duration::from_millis(200));
    let t = p.snapshot().expect("picture");
    assert!(close(cell(&t, 2, 2, 3 % 2, 1), COLOURS[3], 5));
    println!("ok: {:?} {:?}", p.stats(), events.borrow());
}

/// The link stands still, then everything it held back arrives at once: the decoder is healthy.
fn a_burst_after_a_silence_keeps_the_decoder() {
    let units = quarters();
    for decoder in [DecoderChoice::Auto, DecoderChoice::Element("nvh264dec".into()), DecoderChoice::Software] {
        let (p, events) = ready(Options { decoder, memory_only: false }, &units);
        let name = p.stats().decoder;
        for u in units.iter().cycle().take(units.len() * 3) {
            p.input().push(u.clone());
            spin(Duration::from_millis(16));
        }
        events.borrow_mut().clear();
        for _ in 0..2 {
            spin(Duration::from_millis(2_000));
            for u in units.iter().cycle().take(18) {
                p.input().push(u.clone());
            }
            spin(Duration::from_millis(200));
        }
        let seen = events.borrow();
        assert!(!seen.iter().any(|e| matches!(e, Event::Decoder { .. } | Event::Failed(_))), "{name}: {seen:?}");
        assert_eq!(p.stats().decoder, name);
        println!("ok: {name}");
    }
}

/// Hardware gives way to software in the middle of a stream, and the picture stays up meanwhile.
fn falls_back_to_software() {
    let units = quarters();
    let (p, events) = ready(Options::default(), &units);
    if !p.stats().hardware {
        return println!("skipped: no hardware decoder here");
    }
    let first = p.stats().decoder;
    events.borrow_mut().clear();
    p.fail_decoder();
    spin(Duration::from_millis(30));
    assert_eq!(p.format().map(|f| f.upright()), Some((640, 1280)), "the last picture stays");
    let held = p.snapshot().expect("held picture");
    assert!(close(cell(&held, 2, 2, 0, 0), COLOURS[0], 5));
    let mut failures = 0;
    while p.stats().hardware {
        // Another hardware decoder may come first.
        failures += 1;
        assert!(failures < 4);
        events.borrow_mut().clear();
        // Pictures keep coming during the switch; none of them can start the next decoder.
        let (input, late) = (p.input(), units[1].clone());
        let going = Arc::new(AtomicBool::new(true));
        let on = Arc::clone(&going);
        let th = std::thread::spawn(move || {
            while on.load(Ordering::Relaxed) {
                input.push(late.clone());
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        p.fail_decoder();
        spin(Duration::from_millis(60));
        going.store(false, Ordering::Relaxed);
        th.join().expect("feeder");
        assert!(events.borrow().contains(&Event::NeedKeyframe), "{:?}", events.borrow());
    }
    for u in &units {
        p.input().push(u.clone());
        spin(Duration::from_millis(15));
    }
    spin(Duration::from_millis(100));
    assert!(p.stats().decoded_fps >= 0.0 && !p.stats().hardware);
    assert!(close(cell(&p.snapshot().expect("picture"), 2, 2, 1, 1), COLOURS[3], 5));
    assert!(!events.borrow().iter().any(|e| matches!(e, Event::Failed(_))));
    println!("ok: {first} -> {}, {:?}", p.stats().decoder, events.borrow());
}

/// Without GL (GTK Broadway, some virtual machines) GTK draws with cairo.
fn cairo_draws_every_kind_of_picture() {
    let units = quarters();
    let renderer: gsk::Renderer = gsk::CairoRenderer::new().upcast();
    renderer.realize(None::<&gdk::Surface>).expect("cairo");
    for decoder in [DecoderChoice::Auto, DecoderChoice::Element("nvh264dec".into()), DecoderChoice::Software] {
        let (p, _) = ready(Options { decoder, memory_only: false }, &units);
        spin(Duration::from_millis(100));
        let t = Stage::draw(&renderer, &p.paintable(), 320.0, 640.0).expect("drawn");
        for (i, want) in COLOURS.into_iter().enumerate() {
            let got = cell(&t, 2, 2, i as i32 % 2, i as i32 / 2);
            assert!(close(got, want, 6), "{}: quarter {i} is {got:?}", p.stats().decoder);
        }
        println!("ok: {}", p.stats().decoder);
    }
    renderer.unrealize();
}

fn h265_shows_the_right_colours() {
    let Some(enc) = ["vah265enc", "nvh265enc", "x265enc"].into_iter().find(|e| gst::ElementFactory::find(e).is_some())
    else {
        return println!("skipped: no H.265 encoder here");
    };
    let units = collect(&format!(
        "{} ! videoconvert ! video/x-raw,format=NV12,colorimetry=bt709 ! {enc} ! h265parse config-interval=-1 ! \
         video/x-h265,stream-format=byte-stream,alignment=au ! appsink name=out sync=false",
        quarters_source()
    ));
    for decoder in [DecoderChoice::Auto, DecoderChoice::Software] {
        let p = Pipeline::new(Codec::H265, Options { decoder, memory_only: false }, |_| {});
        for _ in 0..3 {
            for u in &units {
                p.input().push(u.clone());
                spin(Duration::from_millis(33));
            }
        }
        spin(Duration::from_millis(300));
        let t = p.snapshot().expect("picture");
        for (i, want) in COLOURS.into_iter().enumerate() {
            let got = cell(&t, 2, 2, i as i32 % 2, i as i32 / 2);
            assert!(close(got, want, 6), "{}: quarter {i} is {got:?}", p.stats().decoder);
        }
        println!("ok: {:?}", p.stats());
    }
}

/// The camera recorder gets the same units as the pipeline; its file must hold every picture.
fn recording_beside_the_view_is_complete() {
    use crate::wireless_video::recorder::{Recorder, Spec, Unit};
    use conduit_scrcpy::config::RecordFormat;
    let units = quarters();
    for (format, demux) in [(RecordFormat::Mp4, "qtdemux"), (RecordFormat::Mkv, "matroskademux")] {
        let path = std::env::temp_dir().join(format!("conduit-bench-{}-{demux}", std::process::id()));
        let recorder = Recorder::start(&path, Spec { format, codec: Codec::H264, sound: None }).expect("recorder");
        let (p, _) = ready(Options::default(), &units);
        for u in &units {
            recorder.push_video(&Unit { data: &u.data, pts_us: u.pts_us, keyframe: u.keyframe, config: u.keyframe, rotation: 0 });
            p.input().push(u.clone());
            spin(Duration::from_millis(10));
        }
        recorder.finish();
        let text = format!(
            "filesrc location=\"{}\" ! {demux} ! h264parse ! avdec_h264 ! appsink name=out sync=false",
            path.display()
        );
        let pictures = collect(&text).len();
        let _ = std::fs::remove_file(&path);
        assert_eq!(pictures, units.len(), "{demux}");
        println!("ok: {demux}, {pictures} pictures");
    }
}

/// Starting and stopping happen on the main thread: they must not be felt.
fn starts_and_stops_quickly() {
    let units = quarters();
    for _ in 0..3 {
        let t0 = Instant::now();
        let (p, _) = ready(Options::default(), &units);
        let up = t0.elapsed();
        let name = p.stats().decoder;
        let t0 = Instant::now();
        drop(p);
        let down = t0.elapsed();
        println!("{name}: first picture after {up:?} (polled every 50 ms), stopped in {down:?}");
        assert!(down < Duration::from_millis(100));
    }
}

#[test]
#[ignore = "needs x264enc and a display server"]
fn checks_with_real_decoders() {
    gtk::init().expect("display");
    for (name, check) in [
        ("colours, rotation, resize", colours_rotation_and_resize_are_right_on_every_path as fn()),
        ("no held pictures", no_decoder_holds_pictures_back),
        ("damaged stream", recovers_from_a_damaged_stream),
        ("cairo", cairo_draws_every_kind_of_picture),
        ("H.265", h265_shows_the_right_colours),
        ("recording", recording_beside_the_view_is_complete),
        ("start and stop", starts_and_stops_quickly),
        ("burst after a silence", a_burst_after_a_silence_keeps_the_decoder),
        // Last: it marks the hardware decoder as failed for this process.
        ("fallback", falls_back_to_software),
    ] {
        println!("-- {name}");
        check();
    }
}
