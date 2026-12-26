//! Does a decoder path survive long use? A driver that crashes takes the app with it, so this runs
//! in a process of its own, without a display (nothing but the GPU's render node):
//!
//! CONDUIT_SOAK="<elements between the parser and the sink>|<size,cut,two,restart,hold,exit,stopped>|<seconds>"
//! CONDUIT_MIRROR_CLIPS=<dir> cargo test -p conduit-gtk video::soak -- --ignored --nocapture

use gst::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The pictures of an Annex B file, parameter sets in front of their keyframe.
pub(super) fn units(name: &str) -> Vec<Vec<u8>> {
    let dir = std::env::var_os("CONDUIT_MIRROR_CLIPS").expect("CONDUIT_MIRROR_CLIPS");
    let d = std::fs::read(std::path::Path::new(&dir).join(name)).expect("clip");
    let mut at: Vec<usize> = (0..d.len() - 5).filter(|i| d[*i..i + 3] == [0, 0, 1]).collect();
    at.push(d.len());
    let (mut out, mut unit, mut picture) = (Vec::new(), Vec::new(), false);
    for w in at.windows(2) {
        let kind = d[w[0] + 3] & 31;
        if kind == 6 || kind == 9 {
            continue;
        }
        let slice = kind == 1 || kind == 5;
        if picture && (!slice || d[w[0] + 4] & 0x80 != 0) {
            out.push(std::mem::take(&mut unit));
            picture = false;
        }
        picture |= slice;
        unit.push(0);
        unit.extend_from_slice(&d[w[0]..w[1]]);
    }
    out
}

struct Run {
    pipeline: gst::Pipeline,
    src: gst_app::AppSrc,
}

fn start(elements: &str, hold: usize, seen: &Arc<AtomicU32>) -> Run {
    let text = format!(
        "appsrc name=s is-live=true format=time caps=video/x-h264,stream-format=byte-stream,alignment=au \
         ! h264parse ! {elements} ! fakesink name=k sync=false async=false enable-last-sample=false"
    );
    let pipeline = gst::parse::launch(&text).expect("pipeline").downcast::<gst::Pipeline>().expect("pipeline");
    let sink = pipeline.by_name("k").and_then(|k| k.static_pad("sink")).expect("sink");
    let (seen, held) = (Arc::clone(seen), Mutex::new(VecDeque::new()));
    let kinds = gst::PadProbeType::BUFFER | gst::PadProbeType::QUERY_DOWNSTREAM;
    sink.add_probe(kinds, move |_, info| match &mut info.data {
        Some(gst::PadProbeData::Buffer(b)) => {
            seen.fetch_add(1, Ordering::Relaxed);
            // GTK keeps the pictures it still draws.
            let mut h = held.lock().expect("held");
            h.push_back(b.clone());
            while h.len() > hold {
                h.pop_front();
            }
            gst::PadProbeReturn::Ok
        }
        Some(gst::PadProbeData::Query(q)) => match q.view_mut() {
            gst::QueryViewMut::Allocation(a) => {
                a.add_allocation_meta::<gst_video::VideoMeta>(None);
                gst::PadProbeReturn::Handled
            }
            _ => gst::PadProbeReturn::Ok,
        },
        _ => gst::PadProbeReturn::Ok,
    });
    pipeline.set_state(gst::State::Playing).expect("playing");
    let src = pipeline.by_name("s").and_downcast::<gst_app::AppSrc>().expect("src");
    Run { pipeline, src }
}

#[test]
#[ignore = "stress: needs clips, crashes with a broken driver"]
fn soak() {
    let spec = std::env::var("CONDUIT_SOAK").expect("CONDUIT_SOAK");
    let parts: Vec<&str> = spec.split('|').collect();
    let (elements, mode, secs) = (parts[0].to_owned(), parts[1].to_owned(), parts[2].parse::<u64>().expect("seconds"));
    gst::init().expect("gst");
    let clips = Arc::new([units("1080x2400.h264"), units("2400x1080.h264")]);
    let (seen, turns) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let end = Instant::now() + Duration::from_secs(secs);
    let threads: Vec<_> = (0..if mode.contains("two") { 2usize } else { 1 })
        .map(|n| {
            let (elements, mode, clips) = (elements.clone(), mode.clone(), Arc::clone(&clips));
            let (seen, turns) = (Arc::clone(&seen), Arc::clone(&turns));
            std::thread::spawn(move || {
                let hold = if mode.contains("hold") { 3 } else { 0 };
                let mut run = start(&elements, hold, &seen);
                let (mut pts, mut k) = (0u64, n);
                while Instant::now() < end {
                    let clip = if mode.contains("size") { &clips[k % 2] } else { &clips[0] };
                    let len = if mode.contains("cut") { 5 + (k * 37) % 50 } else { 120 };
                    for (i, u) in clip.iter().take(len).enumerate() {
                        // The end of the app in the middle of a picture.
                        if mode.contains("exit") && k == n + 1 && i == 40 {
                            if mode.contains("stopped") {
                                let _ = run.pipeline.set_state(gst::State::Null);
                            }
                            println!("SOAK {} pictures, 1 rounds", seen.load(Ordering::Relaxed));
                            std::process::exit(0);
                        }
                        let mut b = gst::Buffer::from_slice(u.clone());
                        b.get_mut().expect("own").set_pts(gst::ClockTime::from_useconds(pts));
                        pts += 16_667;
                        let _ = run.src.push_buffer(b);
                        std::thread::sleep(Duration::from_millis(if mode.contains("exit") { 1 } else { 4 }));
                    }
                    k += 1;
                    turns.fetch_add(1, Ordering::Relaxed);
                    if mode.contains("restart") {
                        let _ = run.pipeline.set_state(gst::State::Null);
                        run = start(&elements, hold, &seen);
                    }
                }
                let _ = run.pipeline.set_state(gst::State::Null);
            })
        })
        .collect();
    for t in threads {
        t.join().expect("thread");
    }
    println!("SOAK {} pictures, {} rounds", seen.load(Ordering::Relaxed), turns.load(Ordering::Relaxed));
}
