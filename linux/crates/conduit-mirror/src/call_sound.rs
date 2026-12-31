//! The sound of a running call, by Conduit's own helper on the phone (`call-helper/`): it hands this computer what
//! is said, and takes this computer's microphone into the call. See `call-helper/src/.../{Main,Wire}.java` for the
//! other end, and `CallSound.swift` and `CallSoundLink.swift` for the Mac's side of the same thing.
//!
//! The helper is reached through the standard input and output of our own adb process and nothing else. Sound is
//! never logged; logs hold times and kinds.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use conduit_adb::{Adb, AdbError, Scid, Serial};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{watch, Notify};

use crate::jar::LocalJar;

#[cfg(call_helper)]
const JAR: Option<(&[u8], &str)> =
    Some((include_bytes!("../call-helper/conduit-call.jar"), include_str!("../call-helper/conduit-call.jar.sha256")));
#[cfg(not(call_helper))]
const JAR: Option<(&[u8], &str)> = None;

/// This build can do it.
pub fn is_built_in() -> bool {
    JAR.is_some()
}

/// Samples a second, one channel, signed 16 bit.
pub const RATE: u32 = 48_000;
/// Of a record's content: 40 ms.
const LONGEST: usize = 3840;
const START: &[u8] = b"conduit-call 1\n";
/// How long it may take to turn the phone's microphone on and leave.
const LEAVE: Duration = Duration::from_secs(3);
/// Sound that waits for the phone, in records: more would only come late.
const WAITING: usize = 6;

/// What a phone allows with the sound of its calls, by its own answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ability {
    pub sdk: u32,
    pub can_record: bool,
    pub can_talk: bool,
}

impl Ability {
    /// `conduit-call sdk=36 take=1 talk=1`, perhaps after lines of the phone's own.
    pub fn parse(output: &str) -> Option<Ability> {
        let line = output.lines().find(|l| l.split_whitespace().next() == Some("conduit-call"))?;
        let value = |key: &str| line.split_whitespace().skip(1).find_map(|w| w.strip_prefix(key)?.strip_prefix('=')?.parse::<u32>().ok());
        Some(Ability { sdk: value("sdk")?, can_record: value("take")? == 1, can_talk: value("talk")? == 1 })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    /// The phone's own microphone: off while this computer's arrives there.
    MicrophoneOff,
    MicrophoneOn,
    CannotTake,
    CannotGive,
    CallIsOver,
}

/// From the phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// Both sides together, for a recording.
    Both(Vec<i16>),
    /// The other side alone, while this computer has the call.
    Other(Vec<i16>),
    News(News),
}

/// One byte for the kind, two for the length (big endian), then the content.
#[derive(Default)]
pub struct Reader {
    waiting: Vec<u8>,
    has_started: bool,
}

impl Reader {
    /// `None`: this is not the helper talking, and nothing after it can be trusted.
    pub fn feed(&mut self, data: &[u8]) -> Option<Vec<Record>> {
        self.waiting.extend_from_slice(data);
        if !self.has_started {
            let Some(at) = self.waiting.windows(START.len()).position(|w| w == START) else {
                return (self.waiting.len() <= 65536).then(Vec::new);
            };
            self.waiting.drain(..at + START.len());
            self.has_started = true;
        }
        let mut records = Vec::new();
        let mut rest = &self.waiting[..];
        while let [kind, high, low, tail @ ..] = rest {
            let length = usize::from(u16::from_be_bytes([*high, *low]));
            if length > LONGEST {
                return None;
            }
            let Some((content, after)) = tail.split_at_checked(length) else { break };
            match (kind, content) {
                (b'B', c) if length % 2 == 0 => records.push(Record::Both(samples(c))),
                (b'O', c) if length % 2 == 0 => records.push(Record::Other(samples(c))),
                (b'N', [n]) => records.extend(news(*n).map(Record::News)),
                _ => return None,
            }
            rest = after;
        }
        let used = self.waiting.len() - rest.len();
        self.waiting.drain(..used);
        Some(records)
    }
}

/// A newer helper may know more.
fn news(n: u8) -> Option<News> {
    Some(match n {
        1 => News::MicrophoneOff,
        2 => News::MicrophoneOn,
        3 => News::CannotTake,
        4 => News::CannotGive,
        5 => News::CallIsOver,
        _ => return None,
    })
}

fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Mode {
    Rest = 0,
    Record = 1,
    Talk = 2,
}

/// To the phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    Mode(Mode),
    /// The user muted themselves here.
    Quiet(bool),
    /// This computer's microphone, at most 40 ms.
    Voice(Vec<i16>),
}

impl Order {
    fn bytes(&self) -> Vec<u8> {
        match self {
            Order::Mode(m) => vec![b'M', 0, 1, *m as u8],
            Order::Quiet(on) => vec![b'Q', 0, 1, u8::from(*on)],
            Order::Voice(samples) => {
                let content: Vec<u8> = samples.iter().take(LONGEST / 2).flat_map(|s| s.to_le_bytes()).collect();
                let length = u16::try_from(content.len()).unwrap_or(0).to_be_bytes();
                [&[b'V', length[0], length[1]], &content[..]].concat()
            }
        }
    }
}

/// Sound on its way from one clock to another: it starts with a little in hand, and leaves out what has piled up
/// during a pause, or everything after it would come late.
pub struct SoundQueue {
    start: usize,
    limit: usize,
    ring: VecDeque<i16>,
    is_filling: bool,
}

impl SoundQueue {
    /// In samples: what it gathers before it gives any, and the most it keeps.
    pub fn new(start: usize, limit: usize) -> SoundQueue {
        SoundQueue { start, limit: limit.max(start).max(1), ring: VecDeque::new(), is_filling: true }
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    pub fn put(&mut self, samples: &[i16]) {
        let samples = &samples[samples.len().saturating_sub(self.limit)..];
        if self.ring.len() + samples.len() > self.limit {
            // Down to what a fresh start has, not just under the limit: else it would cut again and again.
            let keep = self.start.saturating_sub(samples.len()).min(self.ring.len());
            self.ring.drain(..self.ring.len() - keep);
        }
        self.ring.extend(samples);
        if self.ring.len() >= self.start {
            self.is_filling = false;
        }
    }

    /// The next `n`, silence where there is none.
    pub fn take(&mut self, n: usize) -> Vec<i16> {
        let ready = if self.is_filling { 0 } else { n.min(self.ring.len()) };
        let mut out: Vec<i16> = self.ring.drain(..ready).collect();
        out.resize(n, 0);
        if ready < n {
            self.is_filling = true;
        }
        out
    }

    /// Nothing of a call stays in memory.
    pub fn clear(&mut self) {
        self.ring.iter_mut().for_each(|s| *s = 0);
        self.ring.clear();
        self.is_filling = true;
    }
}

/// Both voices in one file.
pub fn mix(a: &[i16], b: &[i16]) -> Vec<i16> {
    a.iter().zip(b).map(|(a, b)| a.saturating_add(*b)).collect()
}

/// Brings the helper to the phone and asks what it allows.
pub async fn ability(adb: &Adb, serial: &Serial) -> Option<Ability> {
    let id = Scid::from_random(crate::session::random_bits());
    bring(adb, serial, id).await.ok()?;
    Ability::parse(&adb.ask_call_helper(serial, id).await.ok()?)
}

async fn bring(adb: &Adb, serial: &Serial, id: Scid) -> Result<(), AdbError> {
    let (jar, sha256) = JAR.ok_or(AdbError::Refused("this build has no call helper"))?;
    let local = LocalJar::write("conduit-call", id, jar)?;
    adb.push_call_helper(serial, local.path(), sha256.trim(), id).await
}

#[derive(Default)]
struct Waiting {
    records: VecDeque<Vec<u8>>,
    is_closed: bool,
}

#[derive(Default)]
struct Outbox {
    waiting: Mutex<Waiting>,
    ready: Notify,
}

impl Outbox {
    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, order: &Order) {
        let mut w = self.waiting();
        // Sound is worth nothing later. Anything else waits its turn.
        if w.is_closed || matches!(order, Order::Voice(_)) && w.records.len() >= WAITING {
            return;
        }
        w.records.push_back(order.bytes());
        drop(w);
        self.ready.notify_one();
    }

    /// Sends what waits until it is closed.
    async fn empty_into(&self, mut to: impl AsyncWrite + Unpin) {
        loop {
            let ready = self.ready.notified();
            let (next, over) = {
                let mut w = self.waiting();
                (w.records.pop_front(), w.is_closed)
            };
            match next {
                Some(bytes) => {
                    if to.write_all(&bytes).await.is_err() || to.flush().await.is_err() {
                        return;
                    }
                }
                None if over => return,
                None => ready.await,
            }
        }
    }
}

/// One run of the helper: `adb shell` with both ends in this app's hands.
#[derive(Clone)]
pub struct CallLink {
    outbox: Arc<Outbox>,
    left: watch::Receiver<()>,
}

impl CallLink {
    /// `on_record` and `on_end` come on the runtime's threads, `on_end` once and last.
    pub async fn start(
        adb: &Adb,
        serial: &Serial,
        on_record: impl Fn(Record) + Send + 'static,
        on_end: impl FnOnce() + Send + 'static,
    ) -> Result<CallLink, AdbError> {
        let id = Scid::from_random(crate::session::random_bits());
        bring(adb, serial, id).await?;
        let mut child = adb.spawn_call_helper(serial, id)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(AdbError::Refused("adb gave no pipes"));
        };
        let outbox = Arc::new(Outbox::default());
        let (alive, left) = watch::channel(());
        let link = CallLink { outbox: Arc::clone(&outbox), left };
        tokio::spawn(async move {
            {
                let reading = read_records(output, on_record);
                tokio::pin!(reading);
                let is_over = tokio::select! {
                    () = &mut reading => true,
                    // Its input is closed with that, which is how the helper knows.
                    () = outbox.empty_into(input) => false,
                };
                if !is_over {
                    let _ = tokio::time::timeout(LEAVE, reading).await;
                }
            }
            outbox.waiting().is_closed = true;
            on_end();
            if tokio::time::timeout(LEAVE, child.wait()).await.is_err() {
                let _ = child.kill().await;
            }
            drop(alive);
        });
        Ok(link)
    }

    pub fn send(&self, order: &Order) {
        self.outbox.put(order);
    }

    /// The helper turns the phone's microphone on and leaves when its input ends. An adb that hangs is ended.
    pub fn close(&self) {
        self.outbox.waiting().is_closed = true;
        self.outbox.ready.notify_one();
    }

    /// Resolves once nothing of it runs any more.
    pub async fn has_left(&self) {
        let mut left = self.left.clone();
        while left.changed().await.is_ok() {}
    }
}

async fn read_records(mut from: impl AsyncRead + Unpin, on_record: impl Fn(Record)) {
    let mut reader = Reader::default();
    let mut buffer = [0; 16384];
    loop {
        let n = match from.read(&mut buffer).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let Some(records) = reader.feed(&buffer[..n]) else {
            log::warn!("call sound: the phone sent something else");
            return;
        };
        records.into_iter().for_each(&on_record);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_phone_allows() {
        let all = Ability { sdk: 36, can_record: true, can_talk: true };
        assert_eq!(Ability::parse("WARNING: linker\nconduit-call sdk=36 take=1 talk=1\n"), Some(all));
        assert_eq!(Ability::parse("conduit-call talk=0 sdk=28 take=0 new=7"), Some(Ability { sdk: 28, can_record: false, can_talk: false }));
        assert_eq!(Ability::parse("conduit-call sdk=36 take=1"), None);
        assert_eq!(Ability::parse("Killed"), None);
    }

    #[test]
    fn records_arrive_in_any_pieces() {
        let mut all = b"some line of the phone\nconduit-call 1\n".to_vec();
        all.extend([b'N', 0, 1, 1, b'B', 0, 4, 1, 0, 0xff, 0xff, b'N', 0, 1, 99, b'O', 0, 2, 0, 0x80, b'N', 0, 1, 5]);
        let want = [Record::News(News::MicrophoneOff), Record::Both(vec![1, -1]), Record::Other(vec![i16::MIN]), Record::News(News::CallIsOver)];
        for size in 1..=all.len() {
            let mut r = Reader::default();
            let got: Vec<Record> = all.chunks(size).flat_map(|c| r.feed(c).unwrap()).collect();
            assert_eq!(got, want, "in pieces of {size}");
        }
    }

    #[test]
    fn what_is_no_record_ends_it() {
        let begin = |rest: &[u8]| Reader::default().feed(&[START, rest].concat());
        assert_eq!(begin(&[b'X', 0, 0]), None);
        assert_eq!(begin(&[b'B', 0x0f, 1]), None, "longer than any");
        assert_eq!(begin(&[b'B', 0, 1, 0]), None, "half a sample");
        assert_eq!(begin(&[b'B', 0, 4, 0]), Some(vec![]), "the rest is on its way");
        assert_eq!(Reader::default().feed(&[b'x'; 65536]), Some(vec![]));
        assert_eq!(Reader::default().feed(&[b'x'; 65537]), None, "no helper there");
    }

    #[test]
    fn records_to_the_phone() {
        assert_eq!(Order::Mode(Mode::Talk).bytes(), [b'M', 0, 1, 2]);
        assert_eq!(Order::Quiet(true).bytes(), [b'Q', 0, 1, 1]);
        assert_eq!(Order::Voice(vec![1, -2]).bytes(), [b'V', 0, 4, 1, 0, 0xfe, 0xff]);
        assert_eq!(Order::Voice(vec![0; 5000]).bytes().len(), 3 + LONGEST);
    }

    #[test]
    fn sound_waits_for_a_little_in_hand() {
        let mut q = SoundQueue::new(4, 10);
        q.put(&[1, 2, 3]);
        assert_eq!(q.take(2), [0, 0]);
        q.put(&[4]);
        assert_eq!(q.take(3), [1, 2, 3]);
        assert_eq!(q.take(3), [4, 0, 0], "ran dry");
        q.put(&[5, 6]);
        assert_eq!(q.take(1), [0], "gathers again");
    }

    #[test]
    fn what_piled_up_is_left_out() {
        let mut q = SoundQueue::new(4, 10);
        q.put(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        q.put(&[10, 11]);
        assert_eq!(q.len(), 4);
        assert_eq!(q.take(4), [8, 9, 10, 11]);
        q.put(&(0..50).collect::<Vec<i16>>());
        assert_eq!(q.take(10), (40..50).collect::<Vec<i16>>());
        q.put(&[1; 5]);
        q.clear();
        assert!(q.is_empty() && q.take(2) == [0, 0]);
    }

    #[test]
    fn both_voices_in_one_file() {
        assert_eq!(mix(&[1, i16::MAX, i16::MIN], &[2, 5, -5]), [3, i16::MAX, i16::MIN]);
    }

    #[tokio::test]
    async fn sound_is_dropped_when_the_phone_takes_none_but_orders_are_not() {
        let box_ = Outbox::default();
        for _ in 0..50 {
            box_.put(&Order::Voice(vec![7; 960]));
        }
        box_.put(&Order::Mode(Mode::Rest));
        box_.waiting().is_closed = true;
        box_.put(&Order::Quiet(true));
        let mut sent = Vec::new();
        box_.empty_into(&mut sent).await;
        assert_eq!(sent.len(), WAITING * (3 + 1920) + 4);
        assert_eq!(sent[sent.len() - 4..], [b'M', 0, 1, 0]);
    }
}
