//! How long a picture takes from the phone's socket to the screen, and what it costs, in a real window:
//! the fake phone's stream, the real engine, decoder and views, and a real compositor. Ignored by
//! default. It needs clips made by ffmpeg or x264enc and a nested Hyprland without a screen, and runs
//! nowhere else: never on the user's desktop.
//!
//! `CONDUIT_LIVE="<view>|<clip>|<width>x<height>|<fps>|<seconds>"`, view: `pc` or `plain`.

use super::meter::TRACE;
use super::{lock, Pipeline};
use crate::embed::testing::{host, until};
use crate::embed::{Session, SessionOptions, State};
use adw::prelude::*;
use conduit_mirror::testing::{clock_us, Clip, FakeConfig};
use conduit_mirror::{NewDisplay, VideoCodec, VideoSource};
use gtk::{gdk, glib};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Nanoseconds each kind of thread of this process has run.
fn threads() -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    let main = std::process::id().to_string();
    for t in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
        let run = std::fs::read_to_string(t.path().join("schedstat")).unwrap_or_default();
        let name = std::fs::read_to_string(t.path().join("comm")).unwrap_or_default();
        let name = name.trim();
        let kind = if t.file_name().to_string_lossy() == main || name.starts_with("video::live") {
            "test/main"
        } else if name.starts_with("tokio") {
            "tokio"
        } else if name.contains("src") || name.contains("queue") || name.contains(":s") {
            "gstreamer"
        } else {
            name
        };
        let ns = run.split(' ').next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        *out.entry(kind.to_owned()).or_default() += ns;
    }
    out
}

/// (render, video, all of them) engine time of a process, ns. i915 and xe name them in fdinfo.
fn gpu(pid: &str) -> BTreeMap<String, u64> {
    let (mut out, mut seen) = (BTreeMap::new(), Vec::new());
    for f in std::fs::read_dir(format!("/proc/{pid}/fdinfo")).into_iter().flatten().flatten() {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        let id = text.lines().find(|l| l.starts_with("drm-client-id")).map(str::to_owned);
        let Some(id) = id.filter(|i| !seen.contains(i)) else { continue };
        seen.push(id);
        for l in text.lines().filter(|l| l.starts_with("drm-engine-") && l.ends_with(" ns")) {
            let mut w = l.trim_start_matches("drm-engine-").split_whitespace();
            if let (Some(name), Some(ns)) = (w.next(), w.next().and_then(|v| v.parse::<u64>().ok())) {
                *out.entry(name.trim_end_matches(':').to_owned()).or_default() += ns;
            }
        }
    }
    out
}

fn compositor() -> Option<String> {
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|p| {
        let name = std::fs::read_to_string(p.path().join("comm")).ok()?;
        (name.trim() == "Hyprland").then(|| p.file_name().to_string_lossy().into_owned())
    })
}

fn cpu_of(pid: &str) -> u64 {
    let tasks = std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten();
    tasks
        .filter_map(|t| std::fs::read_to_string(t.path().join("schedstat")).ok()?.split(' ').next()?.parse::<u64>().ok())
        .sum()
}

fn line(name: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        return println!("  {name:<26} no samples");
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!(
        "  {name:<26} median {:>6.2}  p95 {:>6.2}  p99 {:>6.2}  worst {:>6.2} ms  (n {})",
        at(0.5), at(0.95), at(0.99), at(1.0), v.len()
    );
}

struct Shown {
    stamp_us: u64,
    parts: [f64; 3],
    frame: i64,
    presented_us: Option<i64>,
}

#[test]
#[ignore = "measurement: needs clips and a nested compositor (see the module docs)"]
fn live() {
    let spec = std::env::var("CONDUIT_LIVE").expect("CONDUIT_LIVE");
    let parts: Vec<&str> = spec.split('|').collect();
    let (view, clip, fps, secs) =
        (parts[0], parts[1], parts[3].parse::<u32>().expect("fps"), parts[4].parse::<u64>().expect("seconds"));
    let (w, h) = parts[2].split_once('x').expect("size");
    let (w, h) = (w.parse::<u32>().expect("w"), h.parse::<u32>().expect("h"));
    let codec = if clip.ends_with("265") { VideoCodec::H265 } else { VideoCodec::H264 };
    let pid = compositor().expect("only on the bench's own compositor");

    gtk::init().expect("display");
    adw::init().expect("adw");
    adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
    crate::design::install_standalone(crate::theme::roles::MonetPreset::PixelBlue);
    let app = adw::Application::new(Some("io.conduit.Bench"), gtk::gio::ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk::gio::Cancellable>).expect("app");
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().expect("runtime");
    let clip = Clip::file(clip, codec, w, h).expect("clip");
    let config = FakeConfig { clips: vec![clip], fps, audio: false, real_stamps: true, ..FakeConfig::default() };

    glib::MainContext::default().block_on(async {
        let phone = host(rt.handle(), vec![config]).await;
        phone.real_view.set(true);
        let session = Session::with_host(phone.clone());
        let display = NewDisplay { size: Some((w, h)), dpi: Some(160), flexible: false, ..NewDisplay::default() };
        session.start(SessionOptions {
            source: VideoSource::NewDisplay(display),
            video_codec: codec,
            max_fps: Some(fps),
            audio: conduit_mirror::AudioChoice::Off,
            ..SessionOptions::default()
        });
        until("live", || session.state() == State::Live).await;
        let picture = session.paintable().expect("a picture");
        let shell;
        let window: gtk::Window = match view {
            "pc" => {
                shell = crate::pcmode::bench_shell(&app);
                shell.set_picture(Some(&picture));
                shell.window().clone().upcast()
            }
            _ => {
                let p = gtk::Picture::for_paintable(&picture);
                let win = gtk::Window::builder().application(&app).child(&p).build();
                win.fullscreen();
                win.present();
                win
            }
        };
        until("mapped", || window.is_mapped()).await;
        // Animations of the start are over.
        glib::timeout_future(Duration::from_millis(2_500)).await;

        let clock = window.frame_clock().expect("clock");
        let shown: Rc<RefCell<Vec<Shown>>> = Rc::default();
        let frames = Rc::new(Cell::new(0u32));
        // The two clocks, once: ours for the stamps and GLib's for the compositor's answers.
        let (ours, theirs) = (clock_us(), glib::monotonic_time());
        lock(&TRACE).clear();
        let (list, n) = (Rc::clone(&shown), Rc::clone(&frames));
        let handler = clock.connect_after_paint(move |c| {
            n.set(n.get() + 1);
            let frame = c.frame_counter();
            let mut l = list.borrow_mut();
            for t in lock(&TRACE).drain(..) {
                let ms = |a: Instant, b: Instant| b.saturating_duration_since(a).as_secs_f64() * 1000.0;
                l.push(Shown {
                    stamp_us: t.stamp_us,
                    parts: [ms(t.received, t.decoded), ms(t.decoded, t.drawn), ms(t.received, t.drawn)],
                    frame,
                    presented_us: None,
                });
            }
            for s in l.iter_mut().rev().take(12).filter(|s| s.presented_us.is_none()) {
                if let Some(t) = c.timings(s.frame).filter(|t| t.is_complete() && t.presentation_time() > 0) {
                    s.presented_us = Some(t.presentation_time());
                }
            }
        });
        // How long a click would wait for the main loop.
        let (stop, waits) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(Vec::<f64>::new())));
        let probe = {
            let (stop, waits) = (Arc::clone(&stop), Arc::clone(&waits));
            std::thread::Builder::new()
                .name("probe".into())
                .spawn(move || {
                    while !stop.load(Ordering::Relaxed) {
                        let (at, waits) = (Instant::now(), Arc::clone(&waits));
                        glib::MainContext::default().invoke_with_priority(glib::Priority::DEFAULT, move || {
                            lock(&waits).push(at.elapsed().as_secs_f64() * 1000.0);
                        });
                        std::thread::sleep(Duration::from_millis(3));
                    }
                })
                .expect("probe")
        };
        let before = (threads(), gpu("self"), cpu_of(&pid), gpu(&pid), session.stats());
        let begun = Instant::now();
        glib::timeout_future(Duration::from_secs(secs)).await;
        let took = begun.elapsed().as_secs_f64();
        let after = (threads(), gpu("self"), cpu_of(&pid), gpu(&pid), session.stats());
        stop.store(true, Ordering::Relaxed);
        clock.disconnect(handler);
        probe.join().expect("probe");
        glib::timeout_future(Duration::from_millis(60)).await;

        let sent = after.4.engine.video_frames - before.4.engine.video_frames;
        let l = shown.take();
        let shown_at = |s: &Shown| s.presented_us.map(|p| (p - theirs) as f64 / 1000.0 - (s.stamp_us as f64 - ours as f64) / 1000.0);
        println!("LIVE {spec}");
        let v = &after.4.video;
        println!(
            "  decoder {} (hardware {}, zero copy {}), window {}x{} at {:.2}, {:.1} Mbit/s",
            v.decoder, v.hardware, v.zero_copy, window.width(), window.height(),
            window.surface().map_or(0.0, |s| s.scale()), f64::from(v.kbps) / 1000.0
        );
        println!(
            "  pictures: {sent} sent, {} drawn, {} lost in the engine and before the decoder, {} window frames",
            l.len(), after.4.dropped - before.4.dropped, frames.get()
        );
        line("in to decoded", l.iter().map(|s| s.parts[0]).collect());
        line("decoded to drawn", l.iter().map(|s| s.parts[1]).collect());
        line("in to drawn", l.iter().map(|s| s.parts[2]).collect());
        line("socket to shown", l.iter().filter_map(shown_at).collect());
        let mut at: Vec<f64> = l.iter().filter_map(|s| s.presented_us).map(|p| p as f64 / 1000.0).collect();
        at.dedup();
        line("time between pictures", at.windows(2).map(|w| w[1] - w[0]).collect());
        let w = std::mem::take(&mut *lock(&waits));
        println!("  main loop: {} of {} probes waited over 8 ms", w.iter().filter(|v| **v > 8.0).count(), w.len());
        line("main loop wait", w);
        let per = |a: &BTreeMap<String, u64>, b: &BTreeMap<String, u64>| {
            let mut v: Vec<(String, f64)> = b
                .iter()
                .map(|(k, n)| (k.clone(), n.saturating_sub(a.get(k).copied().unwrap_or(0)) as f64 / 1e6 / sent.max(1) as f64))
                .filter(|(_, ms)| *ms >= 0.005)
                .collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1));
            let sum: f64 = v.iter().map(|v| v.1).sum();
            let list: Vec<String> = v.iter().take(7).map(|(k, ms)| format!("{k} {ms:.2}")).collect();
            format!("{sum:.2} ms ({})", list.join(", "))
        };
        println!("  processor per picture: {}", per(&before.0, &after.0));
        println!("  GPU per picture: {}", per(&before.1, &after.1));
        println!(
            "  compositor per picture: processor {:.2} ms, GPU {}",
            (after.2 - before.2) as f64 / 1e6 / sent.max(1) as f64,
            per(&before.3, &after.3)
        );
        println!("  {took:.1} s, load {}", std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim());
        window.destroy();
        session.stop().await;
    });
    let _ = (gdk::Display::default(), std::any::type_name::<Pipeline>());
    super::stop_all();
}
