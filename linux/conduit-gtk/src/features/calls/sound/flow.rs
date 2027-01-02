//! Where the sound goes, on the threads it comes on (`CallSoundFlow` on the Mac).

use super::engine::{Recorder, VoiceInput};
use conduit_mirror::call_sound::{mix, CallLink, Order, Record, SoundQueue, RATE};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// 20 ms.
const BLOCK: usize = RATE as usize / 50;
/// The phone turns its own microphone on again after 1.5 s without this computer's.
const LATE: Duration = Duration::from_millis(80);
/// A microphone that gives nothing for this long is broken: then the phone's own is better.
const BROKEN: Duration = Duration::from_secs(5);

struct Inner {
    link: Option<CallLink>,
    speakers: Option<VoiceInput>,
    recorder: Option<Arc<Recorder>>,
    on_first: Option<Box<dyn FnOnce() + Send>>,
    is_talking: bool,
    is_muted: bool,
    /// The microphone for the file, which goes by the other side's clock.
    mine: SoundQueue,
    /// When the microphone last gave something: nothing yet means that the phone's own is still on, and stays so.
    spoken: Option<Instant>,
    /// When something last went to the phone.
    sent: Instant,
}

pub struct Flow(Mutex<Inner>);

impl Default for Flow {
    fn default() -> Self {
        Flow(Mutex::new(Inner {
            link: None,
            speakers: None,
            recorder: None,
            on_first: None,
            is_talking: false,
            is_muted: false,
            mine: SoundQueue::new(BLOCK, 15 * BLOCK),
            spoken: None,
            sent: Instant::now(),
        }))
    }
}

impl Flow {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn send_to(&self, link: Option<CallLink>) {
        self.inner().link = link;
    }

    /// The speakers of this computer, once they are open.
    pub fn play_through(&self, speakers: Option<VoiceInput>) {
        self.inner().speakers = speakers;
    }

    pub fn talk(&self, on: bool, is_muted: bool) {
        let mut i = self.inner();
        (i.is_talking, i.is_muted) = (on, is_muted);
        (i.spoken, i.sent) = (None, Instant::now());
        i.mine.clear();
    }

    pub fn mute(&self, on: bool) {
        self.inner().is_muted = on;
    }

    /// `on_first`: once, when the first sound for it comes.
    pub fn record_to(&self, recorder: Option<Arc<Recorder>>, on_first: Option<Box<dyn FnOnce() + Send>>) {
        let mut i = self.inner();
        (i.recorder, i.on_first) = (recorder, on_first);
        i.mine.clear();
    }

    pub fn heard(&self, record: Record) {
        let (samples, is_other) = match record {
            Record::Both(s) => (s, false),
            Record::Other(s) => (s, true),
            Record::News(_) => return,
        };
        if samples.is_empty() {
            return;
        }
        let mut i = self.inner();
        let first = i.on_first.take();
        if let Some(s) = i.speakers.as_ref().filter(|_| is_other) {
            s.play(&samples);
        }
        if let Some(r) = i.recorder.clone() {
            // Under the lock: the pieces must not change places.
            r.add(&if is_other { mix(&samples, &i.mine.take(samples.len())) } else { samples });
        }
        drop(i);
        if let Some(f) = first {
            f();
        }
    }

    /// The microphone. While muted silence goes out: it says that this computer is still there.
    pub fn spoken(&self, samples: &[i16]) {
        let mut i = self.inner();
        i.spoken = Some(Instant::now());
        if i.is_muted {
            i.pass_on(&vec![0; samples.len()]);
        } else {
            i.pass_on(samples);
        }
    }

    /// Every 20 ms while the call is here: silence for a microphone that is just being changed. False: it ended.
    pub fn keep_up(&self) -> bool {
        let mut i = self.inner();
        let late = i.sent.elapsed();
        if i.is_talking && late >= LATE && i.spoken.is_some_and(|t| t.elapsed() < BROKEN) {
            let blocks = usize::try_from(late.as_millis() / 20).unwrap_or(1).min(10);
            i.pass_on(&vec![0; blocks * BLOCK]);
        }
        i.is_talking
    }
}

impl Inner {
    fn pass_on(&mut self, samples: &[i16]) {
        if !self.is_talking {
            return;
        }
        self.sent = Instant::now();
        if self.recorder.is_some() {
            self.mine.put(samples);
        }
        if let Some(l) = &self.link {
            samples.chunks(BLOCK).for_each(|c| l.send(&Order::Voice(c.to_vec())));
        }
    }
}
