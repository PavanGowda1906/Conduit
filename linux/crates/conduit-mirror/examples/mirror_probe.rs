//! Streams a file through the engine from the fake phone and prints counters. Never contacts a phone.
//!
//! ```sh
//! cargo run -p conduit-mirror --features testing --example mirror_probe -- clip.h264 1080 2400 [seconds] [out.h264]
//! ```
//! With an output file the received pictures are written back, to compare them with the input in a decoder.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use conduit_mirror::testing::{Clip, FakeConfig, FakePhone};
use conduit_mirror::{
    AudioCodec, AudioPacket, EndReason, MirrorSession, MirrorSink, SessionOptions, VideoCodec, VideoPacket, VideoSize,
    VirtualDisplayInfo,
};
use zeroize::Zeroizing;

struct Probe {
    started: Instant,
    first: Mutex<Option<Duration>>,
    out: Option<Mutex<std::fs::File>>,
}

impl MirrorSink for Probe {
    fn video_codec(&self, codec: VideoCodec) {
        println!("video codec {codec:?}");
    }
    fn video_size(&self, size: VideoSize) {
        println!("video size {}x{}", size.width, size.height);
    }
    fn video_packet(&self, packet: VideoPacket) {
        if let Some(Ok(mut out)) = self.out.as_ref().map(Mutex::lock) {
            if out.write_all(&packet.data).is_err() {
                println!("could not write the output file");
            }
        }
        if let (false, Ok(mut first)) = (packet.config, self.first.lock()) {
            first.get_or_insert_with(|| self.started.elapsed());
        }
    }
    fn audio_codec(&self, codec: AudioCodec) {
        println!("audio codec {codec:?}");
    }
    fn audio_packet(&self, _: AudioPacket) {}
    fn audio_unavailable(&self) {
        println!("no audio");
    }
    fn display(&self, _: VirtualDisplayInfo) {}
    fn clipboard(&self, _: Zeroizing<String>) {}
    fn clipboard_ack(&self, _: u64) {}
    fn uhid_output(&self, _: u16, _: &[u8]) {}
    fn ended(&self, reason: EndReason) {
        println!("ended: {reason:?}");
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [path, width, height, rest @ ..] = &args[..] else {
        return Err("usage: mirror_probe <file.h264|file.h265> <width> <height> [seconds] [out-file]".into());
    };
    let codec = if path.ends_with("265") { VideoCodec::H265 } else { VideoCodec::H264 };
    let clip = Clip::file(path, codec, width.parse()?, height.parse()?)?;
    let phone = FakePhone::start(FakeConfig { clips: vec![clip], ..FakeConfig::default() }).await?;
    let out = rest.get(1).map(std::fs::File::create).transpose()?.map(Mutex::new);
    let sink = Arc::new(Probe { started: Instant::now(), first: Mutex::new(None), out });
    let options = SessionOptions { video_codec: codec, ..SessionOptions::default() };
    let session =
        MirrorSession::connect(&phone.adb(), &phone.serial(), &phone.install()?, options, sink.clone()).await?;
    println!("connected after {:?}", sink.started.elapsed());
    tokio::time::sleep(Duration::from_secs(rest.first().map_or(Ok(3), |s| s.parse())?)).await;
    println!("first picture after {:?}", sink.first.lock().ok().and_then(|f| *f));
    println!("{:?}", session.stats());
    session.stop().await;
    println!("left behind: {:?}", phone.leftovers());
    Ok(())
}
