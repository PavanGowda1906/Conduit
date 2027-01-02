//! How far something that runs on the phone is: a download, a timer, the way home.
//!
//! It travels behind the records, never inside one: a list's records follow each other without a length, so an older
//! computer would read the next one in the wrong place. Whatever lies behind the last record it skips.
//!
//! ```text
//! Live   len u16 | kind u8 | flags u8 (bit0 bar, bit1 clock, bit2 counts down) | permille u16 | clock i64 | short str
//!
//! Record pushed alone   Record | [Live]
//! notif.list            ... Record * count | [n u16 | (index u16 | Live) * n]
//! ```
//!
//! `clock` counts from the moment of sending (when a stopwatch began, when a timer ends), so the two devices' clocks may differ.

use super::NotificationRecord;
use crate::error::ProtocolError;
use crate::wire::{put_string, Reader};
use std::fmt;

const BAR: u8 = 0x01;
const CLOCK: u8 = 0x02;
const DOWN: u8 = 0x04;
const MAX_SHORT_LEN: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveKind {
    Other,
    Progress,
    Timer,
    Stopwatch,
    Navigation,
    Workout,
    Location,
}

const KINDS: [LiveKind; 7] = [
    LiveKind::Other,
    LiveKind::Progress,
    LiveKind::Timer,
    LiveKind::Stopwatch,
    LiveKind::Navigation,
    LiveKind::Workout,
    LiveKind::Location,
];

#[derive(Clone, PartialEq, Eq)]
pub struct Live {
    pub kind: LiveKind,
    /// 0 to 1000, or [`Live::UNDER_WAY`]; `None` without a bar.
    pub permille: Option<u16>,
    /// Milliseconds from the moment of sending; negative is past.
    pub clock_ms: Option<i64>,
    pub counts_down: bool,
    /// A few words for a narrow place, such as "300 m". Content, as the title is.
    pub short: String,
}

impl fmt::Debug for Live {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Live")
            .field("kind", &self.kind)
            .field("bar", &self.permille.is_some())
            .field("clock", &self.clock_ms.is_some())
            .finish_non_exhaustive()
    }
}

impl Live {
    /// The app says that it goes on, not how far it is.
    pub const UNDER_WAY: u16 = u16::MAX;

    pub(super) fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        let kind = KINDS.iter().position(|k| *k == self.kind).unwrap_or(0) as u8;
        let bit = |on: bool, b: u8| if on { b } else { 0 };
        let flags = bit(self.permille.is_some(), BAR) | bit(self.clock_ms.is_some(), CLOCK) | bit(self.counts_down, DOWN);
        let mut body = vec![kind, flags];
        body.extend_from_slice(&self.permille.unwrap_or(0).to_le_bytes());
        body.extend_from_slice(&self.clock_ms.unwrap_or(0).to_le_bytes());
        put_string(&mut body, &self.short, MAX_SHORT_LEN)?;
        out.extend_from_slice(&(body.len() as u16).to_le_bytes());
        out.extend_from_slice(&body);
        Ok(())
    }

    fn decode_from(r: &mut Reader<'_>) -> Result<Self, ProtocolError> {
        let len = usize::from(r.u16()?);
        let mut body = Vec::with_capacity(len.min(256));
        for _ in 0..len {
            body.push(r.u8()?);
        }
        let mut r = Reader::new(&body);
        let (kind, flags) = (usize::from(r.u8()?), r.u8()?);
        let (permille, clock) = (r.u16()?, r.i64()?);
        let short = r.string(MAX_SHORT_LEN)?;
        r.finish_lenient();
        Ok(Live {
            kind: KINDS.get(kind).copied().unwrap_or(LiveKind::Other),
            permille: (flags & BAR != 0).then(|| if permille == Self::UNDER_WAY { permille } else { permille.min(1000) }),
            clock_ms: (flags & CLOCK != 0).then_some(clock),
            counts_down: flags & DOWN != 0,
            short,
        })
    }

    /// Behind a record that came alone. What can't be read never costs the alert itself.
    pub(super) fn behind_record(mut r: Reader<'_>) -> Option<Self> {
        if r.rest_len() == 0 { None } else { Self::decode_from(&mut r).ok() }
    }

    /// Behind a list: each goes to its record.
    pub(super) fn behind_list(mut r: Reader<'_>, records: &mut [NotificationRecord]) {
        let n = if r.rest_len() == 0 { 0 } else { r.u16().unwrap_or(0) };
        for _ in 0..n {
            let (Ok(at), Ok(live)) = (r.u16(), Self::decode_from(&mut r)) else { return };
            if let Some(rec) = records.get_mut(usize::from(at)) {
                rec.live = Some(live);
            }
        }
    }

    pub(super) fn encode_list(records: &[NotificationRecord], out: &mut Vec<u8>) -> Result<(), ProtocolError> {
        let running: Vec<(u16, &Live)> = records.iter().enumerate().filter_map(|(i, r)| Some((i as u16, r.live.as_ref()?))).collect();
        if running.is_empty() {
            return Ok(());
        }
        out.extend_from_slice(&(running.len() as u16).to_le_bytes());
        for (at, live) in running {
            out.extend_from_slice(&at.to_le_bytes());
            live.encode_into(out)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;

    fn record(key: &str, live: Option<Live>) -> NotificationRecord {
        NotificationRecord {
            key: key.into(),
            package: "com.example.dl".into(),
            app_label: "Files".into(),
            id: 7,
            tag: None,
            post_time_ms: 1_700_000_000_123,
            is_ongoing: true,
            is_sensitive: false,
            is_media: false,
            is_silent: false,
            is_alerting: false,
            is_call: false,
            title: "big.zip".into(),
            text: "34 %".into(),
            actions: vec![],
            live,
        }
    }

    fn bar(permille: u16) -> Live {
        Live { kind: LiveKind::Progress, permille: Some(permille), clock_ms: None, counts_down: false, short: String::new() }
    }

    fn timer() -> Live {
        Live { kind: LiveKind::Timer, permille: None, clock_ms: Some(65_000), counts_down: true, short: "1 min".into() }
    }

    /// What a computer from before this file made of the same bytes: the old reader, word for word.
    fn read_as_before(buf: &[u8]) -> Vec<String> {
        let mut r = Reader::new(buf);
        let _bound = r.bool().unwrap();
        let n = r.u16().unwrap();
        (0..n).map(|_| NotificationRecord::decode_from(&mut r).unwrap().key).collect()
    }

    /// `LiveRowTest.theWireMatchesRust` writes the same bytes on the phone.
    #[test]
    fn the_wire_matches_the_phone() {
        let golden = include_str!("../../testdata/notification_live.hex").trim();
        let bytes: Vec<u8> = (0..golden.len() / 2).map(|i| u8::from_str_radix(&golden[2 * i..2 * i + 2], 16).unwrap()).collect();
        let list = NotificationSnapshot { listener_bound: true, records: vec![record("a", None), record("b", Some(timer())), record("c", Some(bar(340)))] };
        assert_eq!(list.encode().unwrap(), bytes);
        assert_eq!(NotificationSnapshot::decode(&bytes).unwrap(), list);
        assert_eq!(read_as_before(&bytes), ["a", "b", "c"]);
    }

    #[test]
    fn a_record_alone_carries_it_behind() {
        let (plain, running) = (record("a", None).encode().unwrap(), record("a", Some(bar(1))).encode().unwrap());
        assert!(running.starts_with(&plain) && running.len() > plain.len());
        for live in [None, Some(bar(0)), Some(bar(Live::UNDER_WAY)), Some(timer()), Some(Live { clock_ms: Some(-5), counts_down: false, ..timer() })] {
            let rec = record("a", live);
            assert_eq!(NotificationRecord::decode(&rec.encode().unwrap()).unwrap(), rec);
        }
    }

    #[test]
    fn a_broken_or_later_form_never_costs_the_alert() {
        let plain = record("a", None).encode().unwrap();
        let whole = record("a", Some(timer())).encode().unwrap();
        for end in plain.len() + 1..whole.len() {
            assert_eq!(NotificationRecord::decode(&whole[..end]).unwrap(), record("a", None), "cut at {end}");
        }
        // A kind and a field nobody here knows yet.
        let mut later = whole.clone();
        later[plain.len()] += 3;
        later[plain.len() + 2] = 99;
        later.extend([1, 2, 3]);
        let live = NotificationRecord::decode(&later).unwrap().live.unwrap();
        assert_eq!((live.kind, live.clock_ms), (LiveKind::Other, Some(65_000)));
        // An index outside the list, and a count that lies.
        let list = |records| NotificationSnapshot { listener_bound: true, records };
        let mut odd = list(vec![record("a", None)]).encode().unwrap();
        odd.extend([9, 0, 7, 0]);
        bar(5).encode_into(&mut odd).unwrap();
        assert_eq!(NotificationSnapshot::decode(&odd).unwrap(), list(vec![record("a", None)]));
        let mut over = plain.clone();
        bar(2000).encode_into(&mut over).unwrap();
        assert_eq!(NotificationRecord::decode(&over).unwrap().live, Some(bar(1000)));
    }

    #[test]
    fn its_words_reach_no_log() {
        assert!(!format!("{:?}", record("a", Some(Live { short: "Gate 12".into(), ..timer() }))).contains("Gate"));
    }
}
