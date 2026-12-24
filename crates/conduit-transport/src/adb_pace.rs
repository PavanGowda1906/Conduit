//! Keeps adb from waiting a full round trip for every write on the Wi-Fi bridge.
//!
//! In adb's classic transport a socket may have one unacknowledged `WRTE` in the air. Video over a link with a
//! 20 ms round trip then moves in 20 ms steps, and pictures queue on the phone in between. Newer phones know
//! `delayed_ack`: the opener names a number of bytes that may be in the air. The desktop's adb only offers it
//! when its server was started with `ADB_BURST_MODE=1`, and then with 32 MiB, which on a slow link becomes
//! seconds of delay. Conduit neither owns that server nor wants that queue, so the bridge speaks
//! `delayed_ack` to the phone, with a small window, and the classic protocol to adb.
//!
//! Pure: bytes in, bytes out. Without the phone's `delayed_ack` every byte passes unchanged. Contents are never
//! looked at beyond packet heads, the `CNXN` banner and the service name of an `OPEN`, and never logged.

use std::collections::{HashMap, VecDeque};

const CNXN: u32 = u32::from_le_bytes(*b"CNXN");
const OPEN: u32 = u32::from_le_bytes(*b"OPEN");
const OKAY: u32 = u32::from_le_bytes(*b"OKAY");
const CLSE: u32 = u32::from_le_bytes(*b"CLSE");
const WRTE: u32 = u32::from_le_bytes(*b"WRTE");
const STLS: u32 = u32::from_le_bytes(*b"STLS");

const HEAD: usize = 24;
/// adb's `MAX_PAYLOAD`.
const MAX_PAYLOAD: usize = 1024 * 1024;
/// The first protocol version without payload checksums.
const VERSION_NO_SUM: u32 = 0x0100_0001;
const FEATURE: &str = "delayed_ack";

/// Bytes the phone may have in the air per stream. scrcpy's video must not queue: this is about 100 ms of an
/// 8 Mbit/s picture, enough for a round trip of that length.
const LIVE_WINDOW: u32 = 96 * 1024;
const BULK_WINDOW: u32 = 512 * 1024;
/// Bytes adb may have in the air towards the phone per stream.
const UP_WINDOW: u64 = 256 * 1024;
/// More waiting than windows can explain: the phone ignores them.
const MAX_QUEUED: usize = 16 * MAX_PAYLOAD;

/// The other side broke the protocol, or this connection can't be paced: close it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Broken {
    Protocol,
    /// The phone wants TLS, but was already offered `delayed_ack`: connect again without the offer.
    Tls,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Before the phone's `CNXN`; `offered` once the feature was put into adb's banner.
    Greeting { offered: bool },
    Paced,
    /// Unchanged bytes, not even split into packets.
    Through,
}

#[derive(Debug, Default)]
struct Stream {
    phone_id: u32,
    /// Phone to adb: packets waiting for adb's `OKAY` of the one in front of them.
    waiting: VecDeque<Vec<u8>>,
    /// Payload of the packet adb has not acknowledged yet.
    with_adb: Option<u32>,
    /// adb to phone: bytes the phone has not acknowledged, and whether adb still waits for an `OKAY`.
    up: u64,
    owes_okay: bool,
    /// The phone closed it; its `CLSE` follows what is waiting.
    closing: Option<Vec<u8>>,
}

#[derive(Debug, Default)]
struct Splitter(Vec<u8>);

impl Splitter {
    fn next(&mut self) -> Result<Option<Vec<u8>>, Broken> {
        let Some(head) = self.0.get(..HEAD) else { return Ok(None) };
        let len = word(head, 3) as usize;
        if word(head, 0) ^ word(head, 5) != u32::MAX || len > MAX_PAYLOAD {
            return Err(Broken::Protocol);
        }
        if self.0.len() < HEAD + len {
            return Ok(None);
        }
        let rest = self.0.split_off(HEAD + len);
        Ok(Some(std::mem::replace(&mut self.0, rest)))
    }
}

fn word(packet: &[u8], i: usize) -> u32 {
    packet.get(i * 4..i * 4 + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes)
}

fn packet(command: u32, arg0: u32, arg1: u32, payload: &[u8]) -> Vec<u8> {
    let sum = payload.iter().fold(0u32, |s, b| s.wrapping_add(u32::from(*b)));
    let mut out = Vec::with_capacity(HEAD + payload.len());
    // Never longer than MAX_PAYLOAD.
    for w in [command, arg0, arg1, payload.len() as u32, sum, !command] {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out.extend_from_slice(payload);
    out
}

fn has_feature(banner: &[u8]) -> bool {
    let banner = String::from_utf8_lossy(banner);
    let banner = banner.trim_end_matches('\0');
    banner.split(';').filter_map(|p| p.split_once("features=")).any(|(_, l)| l.split(',').any(|f| f == FEATURE))
}

/// adb's banner with the feature added; `None` when it has none to add to, or offers it by itself.
fn offer(banner: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(banner).ok()?.trim_end_matches('\0');
    let at = text.find("features=")? + "features=".len();
    if has_feature(banner) {
        return None;
    }
    let end = text[at..].find(';').map_or(text.len(), |n| at + n);
    let comma = if end == at { "" } else { "," };
    Some(format!("{}{comma}{FEATURE}{}", &text[..end], &text[end..]).into_bytes())
}

/// One adb connection.
#[derive(Debug)]
pub(crate) struct Pace {
    mode: Mode,
    from_adb: Splitter,
    from_phone: Splitter,
    /// By adb's id.
    streams: HashMap<u32, Stream>,
    queued: usize,
}

impl Pace {
    pub(crate) fn new(on: bool) -> Pace {
        Pace {
            mode: if on { Mode::Greeting { offered: false } } else { Mode::Through },
            from_adb: Splitter::default(),
            from_phone: Splitter::default(),
            streams: HashMap::new(),
            queued: 0,
        }
    }

    fn give_up(&mut self) {
        self.mode = Mode::Through;
    }

    /// Bytes adb wrote. Appends what goes to the phone and what goes back to adb.
    pub(crate) fn adb_wrote(&mut self, bytes: &[u8], phone: &mut Vec<u8>, adb: &mut Vec<u8>) -> Result<(), Broken> {
        if self.mode == Mode::Through {
            phone.append(&mut self.from_adb.0);
            phone.extend_from_slice(bytes);
            return Ok(());
        }
        self.from_adb.0.extend_from_slice(bytes);
        if self.mode == (Mode::Greeting { offered: false }) {
            let n = self.from_adb.0.len().min(4);
            if self.from_adb.0[..n] != CNXN.to_le_bytes()[..n] {
                self.give_up();
                phone.append(&mut self.from_adb.0);
                return Ok(());
            }
        }
        while let Some(p) = self.from_adb.next()? {
            match self.mode {
                Mode::Paced => self.paced_from_adb(p, phone, adb),
                _ if word(&p, 0) == CNXN => match offer(&p[HEAD..]) {
                    Some(banner) if word(&p, 1) >= VERSION_NO_SUM => {
                        self.mode = Mode::Greeting { offered: true };
                        phone.extend(packet(CNXN, word(&p, 1), word(&p, 2), &banner));
                    }
                    _ => {
                        self.give_up();
                        phone.extend(p);
                        phone.append(&mut self.from_adb.0);
                        return Ok(());
                    }
                },
                _ => phone.extend(p),
            }
        }
        Ok(())
    }

    /// Bytes the phone wrote. Appends what goes to adb.
    pub(crate) fn phone_wrote(&mut self, bytes: &[u8], adb: &mut Vec<u8>) -> Result<(), Broken> {
        // adb speaks first; before it did, nothing here is known to be adb's protocol.
        if matches!(self.mode, Mode::Through | Mode::Greeting { offered: false }) {
            adb.append(&mut self.from_phone.0);
            adb.extend_from_slice(bytes);
            return Ok(());
        }
        self.from_phone.0.extend_from_slice(bytes);
        while let Some(p) = self.from_phone.next()? {
            match (self.mode, word(&p, 0)) {
                (Mode::Paced, _) => self.paced_from_phone(p, adb)?,
                (_, STLS) => return Err(Broken::Tls),
                (_, CNXN) => {
                    let paced = word(&p, 1) >= VERSION_NO_SUM && has_feature(&p[HEAD..]);
                    adb.extend(p);
                    if paced {
                        self.mode = Mode::Paced;
                    } else {
                        self.give_up();
                        adb.append(&mut self.from_phone.0);
                        return Ok(());
                    }
                }
                _ => adb.extend(p),
            }
        }
        Ok(())
    }

    fn paced_from_adb(&mut self, p: Vec<u8>, phone: &mut Vec<u8>, adb: &mut Vec<u8>) {
        let (command, id, phone_id) = (word(&p, 0), word(&p, 1), word(&p, 2));
        match command {
            OPEN => {
                let live = p[HEAD..].starts_with(b"localabstract:scrcpy_");
                let window = if live { LIVE_WINDOW } else { BULK_WINDOW };
                self.forget(id);
                self.streams.insert(id, Stream::default());
                phone.extend(packet(OPEN, id, window, &p[HEAD..]));
            }
            OKAY => {
                let known = self.streams.contains_key(&id);
                let s = self.streams.entry(id).or_default();
                s.phone_id = phone_id;
                if !known {
                    // adb took a stream the phone opened: this is the phone's first permission.
                    phone.extend(packet(OKAY, id, phone_id, &BULK_WINDOW.to_le_bytes()));
                } else if let Some(n) = s.with_adb.take() {
                    phone.extend(packet(OKAY, id, phone_id, &n.to_le_bytes()));
                    self.hand_over(id, adb);
                }
            }
            WRTE => {
                if let Some(s) = self.streams.get_mut(&id) {
                    s.up += (p.len() - HEAD) as u64;
                    s.owes_okay = s.up >= UP_WINDOW;
                    if !s.owes_okay {
                        adb.extend(packet(OKAY, phone_id, id, &[]));
                    }
                }
                phone.extend(p);
            }
            CLSE => {
                self.forget(id);
                phone.extend(p);
            }
            _ => phone.extend(p),
        }
    }

    fn paced_from_phone(&mut self, p: Vec<u8>, adb: &mut Vec<u8>) -> Result<(), Broken> {
        let (command, phone_id, id) = (word(&p, 0), word(&p, 1), word(&p, 2));
        if command == OPEN {
            // adb expects no window here; it gets its permissions from this side.
            adb.extend(packet(OPEN, phone_id, 0, &p[HEAD..]));
            return Ok(());
        }
        let Some(s) = self.streams.get_mut(&id) else {
            // Closed by adb a moment ago. An OKAY still goes through: adb answers it with a CLSE.
            if command == OKAY {
                adb.extend(packet(OKAY, phone_id, id, &[]));
            } else if command != WRTE {
                adb.extend(p);
            }
            return Ok(());
        };
        match command {
            OKAY => {
                let acked = if p.len() == HEAD + 4 { word(&p, 6) } else { 0 };
                if s.phone_id == 0 {
                    s.phone_id = phone_id;
                    adb.extend(packet(OKAY, phone_id, id, &[]));
                    return Ok(());
                }
                s.up = s.up.saturating_sub(u64::from(acked));
                if s.owes_okay && s.up < UP_WINDOW {
                    s.owes_okay = false;
                    adb.extend(packet(OKAY, phone_id, id, &[]));
                }
            }
            WRTE => {
                self.queued += p.len();
                if self.queued > MAX_QUEUED {
                    return Err(Broken::Protocol);
                }
                s.waiting.push_back(p);
                self.hand_over(id, adb);
            }
            CLSE => {
                s.closing = Some(p);
                self.hand_over(id, adb);
            }
            _ => adb.extend(p),
        }
        Ok(())
    }

    /// The next waiting packet of a stream, if adb is ready for one.
    fn hand_over(&mut self, id: u32, adb: &mut Vec<u8>) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        if s.with_adb.is_some() {
            return;
        }
        if let Some(p) = s.waiting.pop_front() {
            self.queued = self.queued.saturating_sub(p.len());
            s.with_adb = Some((p.len() - HEAD) as u32);
            adb.extend(p);
        } else if let Some(p) = s.closing.take() {
            self.streams.remove(&id);
            adb.extend(p);
        }
    }

    fn forget(&mut self, id: u32) {
        if let Some(s) = self.streams.remove(&id) {
            self.queued = self.queued.saturating_sub(s.waiting.iter().map(Vec::len).sum());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOST: &[u8] = b"host::features=shell_v2,cmd";
    const PHONE: &[u8] = b"device::ro.product.model=X;features=shell_v2,delayed_ack";

    fn split(bytes: &[u8]) -> Vec<(u32, u32, u32, Vec<u8>)> {
        let mut s = Splitter(bytes.to_vec());
        let mut out = Vec::new();
        while let Some(p) = s.next().unwrap() {
            out.push((word(&p, 0), word(&p, 1), word(&p, 2), p[HEAD..].to_vec()));
        }
        assert!(s.0.is_empty());
        out
    }

    struct Run(Pace);

    impl Run {
        fn adb(&mut self, p: Vec<u8>) -> (Vec<(u32, u32, u32, Vec<u8>)>, Vec<(u32, u32, u32, Vec<u8>)>) {
            let (mut phone, mut adb) = (Vec::new(), Vec::new());
            // In pieces, as a socket gives them.
            for c in p.chunks(7) {
                self.0.adb_wrote(c, &mut phone, &mut adb).unwrap();
            }
            (split(&phone), split(&adb))
        }

        fn phone(&mut self, p: Vec<u8>) -> Vec<(u32, u32, u32, Vec<u8>)> {
            let mut adb = Vec::new();
            for c in p.chunks(11) {
                self.0.phone_wrote(c, &mut adb).unwrap();
            }
            split(&adb)
        }

        fn paced() -> Run {
            let mut r = Run(Pace::new(true));
            let (phone, _) = r.adb(packet(CNXN, VERSION_NO_SUM, 1 << 20, HOST));
            assert_eq!(phone[0].3, b"host::features=shell_v2,cmd,delayed_ack");
            assert_eq!(r.phone(packet(CNXN, VERSION_NO_SUM, 1 << 20, PHONE)).len(), 1);
            assert_eq!(r.0.mode, Mode::Paced);
            r
        }

        fn video() -> Run {
            let mut r = Run::paced();
            let (phone, _) = r.adb(packet(OPEN, 5, 0, b"localabstract:scrcpy_1234\0"));
            assert_eq!((phone[0].0, phone[0].1, phone[0].2), (OPEN, 5, LIVE_WINDOW));
            let adb = r.phone(packet(OKAY, 9, 5, &(32u32 << 20).to_le_bytes()));
            assert_eq!(adb, [(OKAY, 9, 5, vec![])]);
            r
        }
    }

    #[test]
    fn adb_sees_one_write_at_a_time_and_the_phone_a_window() {
        let mut r = Run::video();
        assert_eq!(r.phone(packet(WRTE, 9, 5, b"one")), [(WRTE, 9, 5, b"one".to_vec())]);
        assert!(r.phone(packet(WRTE, 9, 5, b"three")).is_empty());
        // The end waits for its turn.
        assert!(r.phone(packet(CLSE, 9, 5, b"")).is_empty());
        let (phone, adb) = r.adb(packet(OKAY, 5, 9, b""));
        assert_eq!(phone, [(OKAY, 5, 9, 3u32.to_le_bytes().to_vec())]);
        assert_eq!(adb, [(WRTE, 9, 5, b"three".to_vec())]);
        let (phone, adb) = r.adb(packet(OKAY, 5, 9, b""));
        assert_eq!(phone[0].3, 5u32.to_le_bytes());
        assert_eq!(adb, [(CLSE, 9, 5, vec![])]);
        assert!(r.0.streams.is_empty() && r.0.queued == 0);
    }

    #[test]
    fn what_adb_writes_is_acknowledged_at_once_up_to_the_window() {
        let mut r = Run::video();
        let (phone, adb) = r.adb(packet(WRTE, 5, 9, b"touch"));
        assert_eq!(phone, [(WRTE, 5, 9, b"touch".to_vec())]);
        assert_eq!(adb, [(OKAY, 9, 5, vec![])]);
        assert!(r.phone(packet(OKAY, 9, 5, &5u32.to_le_bytes())).is_empty(), "adb has its answer already");
        let big = vec![0; UP_WINDOW as usize];
        assert!(r.adb(packet(WRTE, 5, 9, &big)).1.is_empty());
        assert!(r.phone(packet(OKAY, 9, 5, &0u32.to_le_bytes())).is_empty());
        assert_eq!(r.phone(packet(OKAY, 9, 5, &1u32.to_le_bytes())), [(OKAY, 9, 5, vec![])]);
    }

    #[test]
    fn a_stream_the_phone_opens() {
        let mut r = Run::paced();
        assert_eq!(r.phone(packet(OPEN, 7, 32 << 20, b"tcp:1\0")), [(OPEN, 7, 0, b"tcp:1\0".to_vec())]);
        let (phone, _) = r.adb(packet(OKAY, 3, 7, b""));
        assert_eq!(phone, [(OKAY, 3, 7, BULK_WINDOW.to_le_bytes().to_vec())]);
        assert_eq!(r.phone(packet(WRTE, 7, 3, b"x")).len(), 1);
    }

    #[test]
    fn late_packets_of_a_closed_stream() {
        let mut r = Run::video();
        r.phone(packet(WRTE, 9, 5, b"a"));
        r.phone(packet(WRTE, 9, 5, b"b"));
        assert_eq!(r.adb(packet(CLSE, 5, 9, b"")).0.len(), 1);
        assert_eq!(r.0.queued, 0);
        assert!(r.phone(packet(WRTE, 9, 5, b"c")).is_empty());
        // A service the phone could not open.
        r.adb(packet(OPEN, 6, 0, b"shell:\0"));
        assert_eq!(r.phone(packet(CLSE, 0, 6, b"")), [(CLSE, 0, 6, vec![])]);
        assert!(r.0.streams.is_empty());
    }

    #[test]
    fn nothing_changes_without_the_feature() {
        for (on, host, phone) in [
            (false, HOST, PHONE),
            (true, HOST, &b"device::features=shell_v2"[..]),
            // adb in burst mode does it by itself.
            (true, &b"host::features=cmd,delayed_ack"[..], PHONE),
            (true, &b"host::"[..], PHONE),
        ] {
            let mut r = Run(Pace::new(on));
            r.adb(packet(CNXN, VERSION_NO_SUM, 1 << 20, host));
            r.phone(packet(CNXN, VERSION_NO_SUM, 1 << 20, phone));
            assert_eq!(r.0.mode, Mode::Through);
            let open = packet(OPEN, 5, 0, b"localabstract:scrcpy_1\0");
            let (mut p, mut a) = (Vec::new(), Vec::new());
            r.0.adb_wrote(&open, &mut p, &mut a).unwrap();
            assert!(p == open && a.is_empty());
            r.0.phone_wrote(b"any bytes at all", &mut a).unwrap();
            assert_eq!(a, b"any bytes at all");
        }
    }

    #[test]
    fn bytes_that_are_not_adb_pass() {
        let mut r = Pace::new(true);
        let (mut p, mut a) = (Vec::new(), Vec::new());
        r.phone_wrote(b"hello", &mut a).unwrap();
        r.adb_wrote(b"CN", &mut p, &mut a).unwrap();
        r.adb_wrote(b"N", &mut p, &mut a).unwrap();
        assert_eq!((p.as_slice(), a.as_slice(), r.mode), (&b"CNN"[..], &b"hello"[..], Mode::Through));
    }

    #[test]
    fn tls_and_nonsense_end_the_connection() {
        let mut r = Run(Pace::new(true));
        r.adb(packet(CNXN, VERSION_NO_SUM, 1 << 20, HOST));
        assert_eq!(r.0.phone_wrote(&packet(STLS, 0x0100_0000, 0, b""), &mut Vec::new()), Err(Broken::Tls));
        let mut r = Run::paced();
        assert_eq!(r.0.phone_wrote(&[0; 24], &mut Vec::new()), Err(Broken::Protocol));
        // A phone that ignores its window can't fill the memory.
        let mut r = Run::video();
        let big = packet(WRTE, 9, 5, &vec![0; MAX_PAYLOAD]);
        assert!((0..40).any(|_| r.0.phone_wrote(&big, &mut Vec::new()).is_err()));
    }
}
