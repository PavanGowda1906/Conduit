//! Pure H.264 Annex-B parsing for the wireless viewer (no I/O, no logging, no GStreamer).
//!
//! Port of `macos/Conduit/Helpers/AnnexB.swift`. The phone sends access units in Annex-B form
//! (`00 00 00 01` / `00 00 01` start codes). GStreamer's `h264parse` takes Annex-B directly, so
//! unlike the VideoToolbox path no AVCC conversion is needed for decoding; these helpers decide
//! what to feed the decoder (parameter sets, IDR detection) and are kept for parity and tests.

/// NAL unit types the viewer cares about (`nal_unit_type`, the low 5 bits of the header byte).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NalType {
    Slice = 1,
    Idr = 5,
    Sei = 6,
    Sps = 7,
    Pps = 8,
    AccessUnitDelimiter = 9,
    EndOfSequence = 10,
    EndOfStream = 11,
    Filler = 12,
}

impl NalType {
    pub fn from_code(code: u8) -> Option<NalType> {
        Some(match code {
            1 => NalType::Slice,
            5 => NalType::Idr,
            6 => NalType::Sei,
            7 => NalType::Sps,
            8 => NalType::Pps,
            9 => NalType::AccessUnitDelimiter,
            10 => NalType::EndOfSequence,
            11 => NalType::EndOfStream,
            12 => NalType::Filler,
            _ => return None,
        })
    }
}

/// One NAL unit (header byte and payload, without the start code), borrowed from the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nal<'a>(pub &'a [u8]);

impl<'a> Nal<'a> {
    pub fn type_code(&self) -> u8 {
        self.0.first().map_or(0, |b| b & 0x1F)
    }

    pub fn nal_type(&self) -> Option<NalType> {
        NalType::from_code(self.type_code())
    }

    /// Coded slice data (types 1..=5): something the decoder turns into a picture.
    pub fn is_vcl(&self) -> bool {
        (1..=5).contains(&self.type_code())
    }

    pub fn bytes(&self) -> &'a [u8] {
        self.0
    }
}

/// Splits an Annex-B byte stream into NAL units. Bytes before the first start code are ignored;
/// trailing zero bytes of a unit (the leading zero of a 4-byte start code or
/// `trailing_zero_8bits`) are trimmed. Empty units are skipped.
pub fn split(stream: &[u8]) -> Vec<Nal<'_>> {
    let n = stream.len();
    let mut starts: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i + 2 < n {
        if stream[i] == 0 && stream[i + 1] == 0 && stream[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (idx, &(_, payload)) in starts.iter().enumerate() {
        let mut end = starts.get(idx + 1).map_or(n, |s| s.0);
        while end > payload && stream[end - 1] == 0 {
            end -= 1;
        }
        if end > payload {
            out.push(Nal(&stream[payload..end]));
        }
    }
    out
}

/// Latest SPS and PPS found in `nals`.
pub fn parameter_sets<'a>(nals: &[Nal<'a>]) -> Option<(&'a [u8], &'a [u8])> {
    let sps = nals.iter().rev().find(|n| n.nal_type() == Some(NalType::Sps))?;
    let pps = nals.iter().rev().find(|n| n.nal_type() == Some(NalType::Pps))?;
    Some((sps.0, pps.0))
}

pub fn contains_idr(nals: &[Nal<'_>]) -> bool {
    nals.iter().any(|n| n.nal_type() == Some(NalType::Idr))
}

pub fn contains_vcl(nals: &[Nal<'_>]) -> bool {
    nals.iter().any(Nal::is_vcl)
}

pub fn contains_parameter_sets(nals: &[Nal<'_>]) -> bool {
    parameter_sets(nals).is_some()
}

/// `00 00 00 01 SPS 00 00 00 01 PPS`: prepended to an IDR access unit that arrives without
/// in-band parameter sets (they came in an earlier config-only frame).
pub fn parameter_set_prefix(sps: &[u8], pps: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sps.len() + pps.len() + 8);
    for unit in [sps, pps] {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

/// Every NAL unit except parameter sets, delimiters and filler, each prefixed by its 4-byte
/// big-endian length (AVCC sample form). Kept for parity with the macOS helper and for tests.
pub fn avcc_sample(nals: &[Nal<'_>]) -> Vec<u8> {
    const SKIP: [u8; 6] = [7, 8, 9, 12, 10, 11];
    let mut out = Vec::new();
    for nal in nals {
        if SKIP.contains(&nal.type_code()) {
            continue;
        }
        let Ok(len) = u32::try_from(nal.0.len()) else { continue };
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(nal.0);
    }
    out
}

/// Annex-B access unit -> AVCC sample bytes.
pub fn avcc(stream: &[u8]) -> Vec<u8> {
    avcc_sample(&split(stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: [u8; 4] = [0x67, 0x42, 0x00, 0x1F];
    const PPS: [u8; 3] = [0x68, 0xCE, 0x3C];
    const IDR: [u8; 3] = [0x65, 0x88, 0x84];

    fn au(units: &[&[u8]], four: bool) -> Vec<u8> {
        let mut v = Vec::new();
        for u in units {
            if four {
                v.push(0);
            }
            v.extend_from_slice(&[0, 0, 1]);
            v.extend_from_slice(u);
        }
        v
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        for four in [false, true] {
            let s = au(&[&SPS, &PPS, &IDR], four);
            let nals = split(&s);
            assert_eq!(nals.len(), 3);
            assert_eq!(nals[0].bytes(), &SPS);
            assert_eq!(nals[1].bytes(), &PPS);
            assert_eq!(nals[2].bytes(), &IDR);
            assert_eq!(nals[2].nal_type(), Some(NalType::Idr));
        }
    }

    #[test]
    fn mixed_codes_garbage_prefix_and_trailing_zeros() {
        let mut s = vec![0xAA, 0xBB];
        s.extend_from_slice(&[0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0]);
        let nals = split(&s);
        assert_eq!(nals, vec![Nal(&[0x67, 1]), Nal(&[0x68, 2])]);
    }

    #[test]
    fn empty_and_degenerate_inputs() {
        assert!(split(&[]).is_empty());
        assert!(split(&[0, 0]).is_empty());
        assert!(split(&[0, 0, 1]).is_empty());
        assert!(split(&[0, 0, 1, 0, 0, 1]).is_empty());
        assert!(split(&[1, 2, 3, 4]).is_empty());
        assert_eq!(Nal(&[]).type_code(), 0);
        assert_eq!(Nal(&[]).nal_type(), None);
    }

    #[test]
    fn finds_latest_parameter_sets_and_idr() {
        let sps2 = [0x67, 0x64, 0x00, 0x28];
        let s = au(&[&SPS, &PPS, &sps2, &IDR], true);
        let nals = split(&s);
        assert_eq!(parameter_sets(&nals), Some((&sps2[..], &PPS[..])));
        assert!(contains_idr(&nals) && contains_vcl(&nals));
        let p = au(&[&[0x41, 0x9A]], true);
        let nals = split(&p);
        assert!(parameter_sets(&nals).is_none());
        assert!(!contains_idr(&nals) && contains_vcl(&nals));
        let cfg = au(&[&SPS, &PPS], true);
        assert!(!contains_vcl(&split(&cfg)) && contains_parameter_sets(&split(&cfg)));
    }

    #[test]
    fn nal_type_reads_low_five_bits() {
        assert_eq!(Nal(&[0x65]).type_code(), 5);
        assert_eq!(Nal(&[0x25]).type_code(), 5);
        assert_eq!(Nal(&[0x06]).nal_type(), Some(NalType::Sei));
        assert_eq!(Nal(&[0x09]).nal_type(), Some(NalType::AccessUnitDelimiter));
        assert_eq!(Nal(&[0x13]).nal_type(), None);
    }

    #[test]
    fn avcc_drops_parameter_sets_and_prefixes_lengths() {
        let s = au(&[&[0x09, 0xF0], &SPS, &PPS, &[0x06, 1, 2], &IDR, &[0x0C, 0xFF]], true);
        let out = avcc(&s);
        let mut want = vec![0, 0, 0, 3, 0x06, 1, 2];
        want.extend_from_slice(&[0, 0, 0, 3]);
        want.extend_from_slice(&IDR);
        assert_eq!(out, want);
        assert!(avcc(&au(&[&SPS, &PPS], false)).is_empty());
    }

    #[test]
    fn prefix_round_trips_through_split() {
        let p = parameter_set_prefix(&SPS, &PPS);
        let nals = split(&p);
        assert_eq!(parameter_sets(&nals), Some((&SPS[..], &PPS[..])));
    }
}
