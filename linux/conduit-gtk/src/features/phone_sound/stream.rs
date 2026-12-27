//! One run of the phone's sound: an engine session with nothing else in it, played on this computer's default
//! output. The phone's own speaker is silent meanwhile. Sound is never logged or stored.

use crate::embed::host::Speaker;
use crate::video::audio::{Format, Player};
use conduit_adb::{Adb, Serial};
use conduit_mirror::{
    AudioCodec, AudioPacket, EndReason, MirrorSession, MirrorSink, ServerInstall, SessionOptions, VideoCodec,
    VideoPacket, VideoSize,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};

/// How long the stream before this one may take to leave the phone.
const BEFORE_WAIT: Duration = Duration::from_secs(8);
/// Between tries to open the output again after it went away.
const REOPEN: Duration = Duration::from_secs(3);

pub type MakeSpeaker = Arc<dyn Fn(Format) -> Result<Box<dyn Speaker>, String> + Send + Sync>;

/// The default output, with a delay that hides an uneven link.
pub fn default_speaker() -> MakeSpeaker {
    Arc::new(|format| {
        let player = Player::steady(format)?;
        let input = player.input();
        Ok(Box::new(crate::embed::host::PlayerSpeaker(player, input)) as Box<dyn Speaker>)
    })
}

/// Closed once nothing of a stream is on the phone any more.
pub type Clean = watch::Receiver<()>;

pub async fn wait_clean(list: Vec<Clean>) {
    let all = async {
        for mut c in list {
            while c.changed().await.is_ok() {}
        }
    };
    if tokio::time::timeout(BEFORE_WAIT, all).await.is_err() {
        log::warn!("phone sound: the phone was not cleaned up in time");
    }
}

pub struct Start {
    pub adb: Adb,
    pub serial: Serial,
    /// The installed scrcpy program, for its server when the app has none of its own.
    pub scrcpy: Option<PathBuf>,
    pub speaker: MakeSpeaker,
    /// Streams that are still leaving the phone.
    pub before: Vec<Clean>,
}

/// Dropping it ends the sound and cleans the phone up.
pub struct Stream {
    _stop: watch::Sender<()>,
    clean: Clean,
}

impl Stream {
    /// `ended` gets why the sound ended by itself. It is not called for a dropped stream.
    pub fn open(runtime: &tokio::runtime::Handle, start: Start, ended: impl FnOnce(Option<String>) + Send + 'static) -> Stream {
        let (stop, mut stopped) = watch::channel(());
        let (alive, clean) = watch::channel(());
        let (over, mut ends) = mpsc::unbounded_channel();
        let Start { adb, serial, scrcpy, speaker, before } = start;
        runtime.spawn(async move {
            let sink = Arc::new(Sink { make: speaker, out: Mutex::default(), over, _alive: alive });
            let connect = async {
                wait_clean(before).await;
                let install = ServerInstall::find(scrcpy.as_deref()).await?;
                MirrorSession::connect(&adb, &serial, &install, SessionOptions::sound_alone(), sink).await
            };
            let session = tokio::select! {
                biased;
                () = dropped(&mut stopped) => return,
                r = connect => match r {
                    Ok(s) => s,
                    Err(e) => return ended(Some(e.to_string())),
                },
            };
            tokio::select! {
                biased;
                () = dropped(&mut stopped) => session.stop().await,
                why = ends.recv() => {
                    session.stop().await;
                    ended(why.flatten());
                }
            }
        });
        Stream { _stop: stop, clean }
    }

    pub fn clean(&self) -> Clean {
        self.clean.clone()
    }
}

/// Resolves when the sender is gone; nothing is ever sent.
async fn dropped(stop: &mut watch::Receiver<()>) {
    while stop.changed().await.is_ok() {}
}

#[derive(Default)]
struct Out {
    speaker: Option<Box<dyn Speaker>>,
    format: Option<Format>,
    tried: Option<Instant>,
}

/// Where the engine puts the sound. Its last clone goes when the phone is clean.
struct Sink {
    make: MakeSpeaker,
    out: Mutex<Out>,
    over: mpsc::UnboundedSender<Option<String>>,
    _alive: watch::Sender<()>,
}

impl Sink {
    fn out(&self) -> MutexGuard<'_, Out> {
        self.out.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self, format: Format) -> Result<(), String> {
        let made = (self.make)(format);
        let mut o = self.out();
        (o.format, o.tried) = (Some(format), Some(Instant::now()));
        o.speaker = Some(made?);
        Ok(())
    }
}

impl MirrorSink for Sink {
    fn video_codec(&self, _codec: VideoCodec) {}
    fn video_size(&self, _size: VideoSize) {}
    fn video_packet(&self, _packet: VideoPacket) {}

    fn audio_codec(&self, codec: AudioCodec) {
        let channels = u8::try_from(AudioCodec::CHANNELS).unwrap_or(2);
        let format = match codec {
            AudioCodec::Opus => Format::Opus { channels },
            AudioCodec::RawS16Le => Format::S16 { rate: AudioCodec::SAMPLE_RATE, channels },
        };
        if let Err(why) = self.open(format) {
            let _ = self.over.send(Some(why));
        }
    }

    fn audio_packet(&self, p: AudioPacket) {
        if p.config {
            return;
        }
        let again = {
            let mut o = self.out();
            match &o.speaker {
                Some(s) if !s.failed() => return s.push(p.data),
                // The headphones were unplugged or the sound server restarted.
                _ if o.tried.is_some_and(|t| t.elapsed() >= REOPEN) => {
                    drop(o.speaker.take());
                    o.format
                }
                _ => None,
            }
        };
        if let Some(format) = again {
            let _ = self.open(format);
        }
    }

    fn ended(&self, reason: EndReason) {
        let _ = self.over.send(match reason {
            EndReason::ServerFailed(why) => why,
            _ => None,
        });
    }
}
