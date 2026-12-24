//! What to feed a decoder: parameter sets, keyframes and recovery, for H.264 and H.265 Annex-B
//! access units (pure, no I/O, no logging).

use super::{sps, Codec};

/// One incoming access unit after [`Gate::on_unit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Feed {
    /// Nothing to decode: parameter sets only (remembered), or waiting for a keyframe.
    Skip,
    /// A keyframe arrived but its parameter sets are unknown: ask for a new one.
    NeedKeyframe,
    /// Decode these bytes. Keyframes always carry their parameter sets.
    Push { data: Vec<u8>, keyframe: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Params(usize),
    Delimiter,
    Picture { key: bool },
    Other,
}

fn kind(codec: Codec, header: u8) -> Kind {
    match codec {
        Codec::H264 => match header & 0x1F {
            7 => Kind::Params(1),
            8 => Kind::Params(2),
            9 => Kind::Delimiter,
            t @ 1..=5 => Kind::Picture { key: t == 5 },
            _ => Kind::Other,
        },
        Codec::H265 => match (header >> 1) & 0x3F {
            32 => Kind::Params(0),
            33 => Kind::Params(1),
            34 => Kind::Params(2),
            35 => Kind::Delimiter,
            t @ 0..=31 => Kind::Picture { key: (16..=21).contains(&t) },
            _ => Kind::Other,
        },
    }
}

/// Offset of the next `00 00 01` at or after `from` (the start of the three bytes).
fn start_code(data: &[u8], from: usize) -> Option<usize> {
    data.get(from..)?.windows(3).position(|w| w == [0, 0, 1]).map(|p| p + from)
}

/// The units in front of the first picture slice, and that slice. Scanning stops there, so a
/// P-frame costs a handful of bytes whatever its size.
struct Head {
    /// `(kind, payload start, payload end)`, without start codes.
    units: Vec<(Kind, usize, usize)>,
    /// `(start code offset, is a random access point)` of the first slice.
    picture: Option<(usize, bool)>,
}

fn head(codec: Codec, data: &[u8]) -> Head {
    let mut units = Vec::new();
    let mut at = start_code(data, 0);
    while let Some(code) = at {
        let start = code + 3;
        let Some(&header) = data.get(start) else { break };
        let k = kind(codec, header);
        if let Kind::Picture { key } = k {
            return Head { units, picture: Some((code, key)) };
        }
        at = start_code(data, start);
        let mut end = at.unwrap_or(data.len());
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        units.push((k, start, end));
    }
    Head { units, picture: None }
}

/// Never shows a broken picture: after a new stream or an error, units are skipped until a
/// keyframe arrives, and a keyframe always goes in with its parameter sets.
#[derive(Debug, Clone)]
pub struct Gate {
    codec: Codec,
    /// VPS, SPS, PPS as Annex-B, ready to prepend. The H.264 SPS is the low-delay one.
    params: [Vec<u8>; 3],
    need_key: bool,
}

impl Gate {
    pub fn new(codec: Codec) -> Gate {
        Gate { codec, params: Default::default(), need_key: true }
    }

    /// The decoder lost its place: wait for the next keyframe (parameter sets are kept).
    pub fn resync(&mut self) {
        self.need_key = true;
    }

    pub fn waiting(&self) -> bool {
        self.need_key
    }

    fn has_params(&self) -> bool {
        let first = usize::from(self.codec == Codec::H264);
        self.params[first..].iter().all(|p| !p.is_empty())
    }

    /// Remembers the parameter sets in `head` (each kind present replaces its predecessor).
    fn learn(&mut self, data: &[u8], head: &Head) -> bool {
        let mut fresh: [Vec<u8>; 3] = Default::default();
        for &(k, start, end) in &head.units {
            if let Kind::Params(slot) = k {
                let nal = &data[start..end];
                let patched = if self.codec == Codec::H264 && slot == 1 { sps::low_delay(nal) } else { None };
                fresh[slot].extend_from_slice(&[0, 0, 0, 1]);
                fresh[slot].extend_from_slice(patched.as_deref().unwrap_or(nal));
            }
        }
        let mut any = false;
        for (slot, new) in fresh.into_iter().enumerate() {
            if !new.is_empty() {
                self.params[slot] = new;
                any = true;
            }
        }
        any
    }

    pub fn on_unit(&mut self, keyframe: bool, data: Vec<u8>) -> Feed {
        let head = head(self.codec, &data);
        let learned = self.learn(&data, &head);
        let Some((slice, random_access)) = head.picture else { return Feed::Skip };
        let key = keyframe || random_access;
        if self.need_key && !key {
            return Feed::Skip;
        }
        if !self.has_params() {
            self.need_key = true;
            return Feed::NeedKeyframe;
        }
        self.need_key = false;
        if !key && !learned {
            return Feed::Push { data, keyframe: false };
        }
        let mut out = Vec::with_capacity(data.len() + 256);
        for p in &self.params {
            out.extend_from_slice(p);
        }
        for &(k, start, end) in &head.units {
            if k == Kind::Other {
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(&data[start..end]);
            }
        }
        out.push(0);
        out.extend_from_slice(&data[slice..]);
        Feed::Push { data: out, keyframe: key }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wireless_video::annexb;

    const PPS: &[u8] = &[0, 0, 0, 1, 0x68, 0xCE, 0x3C];
    const IDR: &[u8] = &[0, 0, 0, 1, 0x65, 0x88, 0x84];
    const P: &[u8] = &[0, 0, 1, 0x41, 0x9A, 0, 0, 1, 0x41, 0x9B];
    const SEI: &[u8] = &[0, 0, 1, 0x06, 0x05, 0x80];
    const AUD: &[u8] = &[0, 0, 0, 1, 0x09, 0x10];

    fn sps() -> Vec<u8> {
        let clip = include_bytes!("clips/probe.h264");
        let nals = annexb::split(clip);
        let s = nals.iter().find(|n| n.type_code() == 7).expect("sps");
        [&[0u8, 0, 0, 1][..], s.bytes()].concat()
    }

    fn types(f: &Feed) -> Vec<u8> {
        match f {
            Feed::Push { data, .. } => annexb::split(data).iter().map(|n| n.type_code()).collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn waits_for_a_decodable_keyframe() {
        let mut g = Gate::new(Codec::H264);
        assert_eq!(g.on_unit(false, P.to_vec()), Feed::Skip);
        assert_eq!(g.on_unit(true, IDR.to_vec()), Feed::NeedKeyframe);
        assert!(g.waiting());
        // Parameter sets in their own unit are remembered and put in front of the next keyframe.
        assert_eq!(g.on_unit(false, [&sps()[..], PPS].concat()), Feed::Skip);
        assert_eq!(types(&g.on_unit(false, IDR.to_vec())), [7, 8, 5]);
        assert!(!g.waiting());
        // A P-frame passes through untouched, every slice of it.
        assert_eq!(g.on_unit(false, P.to_vec()), Feed::Push { data: P.to_vec(), keyframe: false });
        g.resync();
        assert_eq!(g.on_unit(false, P.to_vec()), Feed::Skip);
        assert_eq!(types(&g.on_unit(true, IDR.to_vec())), [7, 8, 5]);
    }

    #[test]
    fn keyframes_carry_the_low_delay_sps_once() {
        let mut g = Gate::new(Codec::H264);
        let unit = [AUD, &sps()[..], PPS, SEI, IDR].concat();
        let f = g.on_unit(true, unit);
        assert_eq!(types(&f), [7, 8, 6, 5]);
        let Feed::Push { data, keyframe: true } = f else { panic!("pushed") };
        let nals = annexb::split(&data);
        assert_eq!(sps::low_delay(nals[0].bytes()), None, "already rewritten");
        assert_ne!(nals[0].bytes(), &sps()[4..]);
    }

    #[test]
    fn h265_needs_all_three_parameter_sets() {
        let nal = |t: u8| vec![0, 0, 0, 1, t << 1, 1, 0xAA];
        let mut g = Gate::new(Codec::H265);
        assert_eq!(g.on_unit(false, [nal(33), nal(34)].concat()), Feed::Skip);
        assert_eq!(g.on_unit(true, nal(19)), Feed::NeedKeyframe);
        assert_eq!(g.on_unit(false, nal(32)), Feed::Skip);
        let Feed::Push { data, keyframe: true } = g.on_unit(false, nal(20)) else { panic!("pushed") };
        assert_eq!(data, [nal(32), nal(33), nal(34), nal(20)].concat());
        assert_eq!(g.on_unit(false, nal(1)), Feed::Push { data: nal(1), keyframe: false });
    }

    #[test]
    fn garbage_is_skipped() {
        let mut g = Gate::new(Codec::H264);
        for junk in [&[][..], &[0, 0, 1], &[1, 2, 3, 4], &[0, 0, 1, 0x67]] {
            assert_eq!(g.on_unit(false, junk.to_vec()), Feed::Skip);
        }
    }
}
