//! H.264 SPS rewriting for zero-frame output delay (pure, no I/O, no logging).
//!
//! A stream that does not say how far pictures are reordered makes a spec-following decoder hold
//! back pictures until its picture buffer is full. Measured with `vah264dec` and `nvh264dec` on a
//! 1080x2400 stream without that information: 16 pictures (270 ms at 60 fps) with picture order
//! type 0, and one picture whenever the declared buffer has no spare slot. Phone encoders used for
//! live video never emit B-frames, but many do not say so. [`low_delay`] writes the missing
//! `bitstream_restriction`: no reordering, and one buffer slot more than the reference pictures.
//! A stream that itself announces reordering is left alone.

/// Largest `max_dec_frame_buffering` any level allows.
const MAX_DPB: u32 = 16;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.pos / 8)?;
        let b = (byte >> (7 - self.pos % 8)) & 1;
        self.pos += 1;
        Some(u32::from(b))
    }

    fn bits(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | self.bit()?;
        }
        Some(v)
    }

    fn skip(&mut self, n: usize) -> Option<()> {
        self.pos += n;
        (self.pos <= self.data.len() * 8).then_some(())
    }

    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.bits(zeros)?)
    }

    fn se(&mut self) -> Option<i32> {
        let k = i64::from(self.ue()?);
        i32::try_from(if k % 2 == 1 { (k + 1) / 2 } else { -(k / 2) }).ok()
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    used: usize,
}

impl Writer {
    fn bit(&mut self, b: u32) {
        if self.used.is_multiple_of(8) {
            self.out.push(0);
        }
        if b & 1 == 1 {
            if let Some(last) = self.out.last_mut() {
                *last |= 1 << (7 - self.used % 8);
            }
        }
        self.used += 1;
    }

    fn bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            self.bit(v >> i);
        }
    }

    fn ue(&mut self, v: u32) {
        let v = v.saturating_add(1);
        let len = 32 - v.leading_zeros();
        self.bits(0, len - 1);
        self.bits(v, len);
    }

    /// `rbsp_trailing_bits`.
    fn finish(mut self) -> Vec<u8> {
        self.bit(1);
        self.out
    }
}

/// Removes emulation prevention bytes (`00 00 03` -> `00 00`).
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn escape(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + 4);
    let mut zeros = 0;
    for &b in rbsp {
        if zeros >= 2 && b <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

fn skip_scaling_list(r: &mut Reader<'_>, size: usize) -> Option<()> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            next = (last + r.se()?).rem_euclid(256);
        }
        if next != 0 {
            last = next;
        }
    }
    Some(())
}

fn skip_hrd(r: &mut Reader<'_>) -> Option<()> {
    let count = r.ue()?;
    if count > 31 {
        return None;
    }
    r.skip(8)?;
    for _ in 0..=count {
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
    }
    r.skip(20)
}

/// What the rewrite needs to know: where the kept bits end, and the numbers around them.
struct Parsed {
    /// Bits to copy verbatim (NAL header included), up to and excluding the flag that is rewritten.
    keep: usize,
    /// The kept bits stop before `vui_parameters_present_flag` (there is no VUI).
    no_vui: bool,
    refs: u32,
    /// `(motion_over_boundaries, bytes, bits, log2_h, log2_v, reorder, buffering)` when present.
    restriction: Option<[u32; 7]>,
}

fn parse(rbsp: &[u8]) -> Option<Parsed> {
    let mut r = Reader { data: rbsp, pos: 0 };
    r.skip(8)?;
    let profile = r.bits(8)?;
    r.skip(16)?;
    r.ue()?;
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma = r.ue()?;
        if chroma == 3 {
            r.skip(1)?;
        }
        r.ue()?;
        r.ue()?;
        r.skip(1)?;
        if r.bit()? == 1 {
            for i in 0..(if chroma == 3 { 12 } else { 8 }) {
                if r.bit()? == 1 {
                    skip_scaling_list(&mut r, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    r.ue()?;
    match r.ue()? {
        0 => {
            r.ue()?;
        }
        1 => {
            r.skip(1)?;
            r.se()?;
            r.se()?;
            for _ in 0..r.ue()?.min(255) {
                r.se()?;
            }
        }
        2 => {}
        _ => return None,
    }
    let refs = r.ue()?;
    r.skip(1)?;
    r.ue()?;
    r.ue()?;
    // Interlaced streams keep their timing.
    if r.bit()? == 0 {
        return None;
    }
    r.skip(1)?;
    if r.bit()? == 1 {
        for _ in 0..4 {
            r.ue()?;
        }
    }
    let vui_at = r.pos;
    if r.bit()? == 0 {
        return Some(Parsed { keep: vui_at, no_vui: true, refs, restriction: None });
    }
    if r.bit()? == 1 && r.bits(8)? == 255 {
        r.skip(32)?;
    }
    if r.bit()? == 1 {
        r.skip(1)?;
    }
    if r.bit()? == 1 {
        r.skip(4)?;
        if r.bit()? == 1 {
            r.skip(24)?;
        }
    }
    if r.bit()? == 1 {
        r.ue()?;
        r.ue()?;
    }
    if r.bit()? == 1 {
        r.skip(65)?;
    }
    let nal_hrd = r.bit()? == 1;
    if nal_hrd {
        skip_hrd(&mut r)?;
    }
    let vcl_hrd = r.bit()? == 1;
    if vcl_hrd {
        skip_hrd(&mut r)?;
    }
    if nal_hrd || vcl_hrd {
        r.skip(1)?;
    }
    r.skip(1)?;
    let keep = r.pos;
    let restriction = if r.bit()? == 1 {
        let mut v = [r.bit()?, 0, 0, 0, 0, 0, 0];
        for x in v.iter_mut().skip(1) {
            *x = r.ue()?;
        }
        Some(v)
    } else {
        None
    };
    Some(Parsed { keep, no_vui: false, refs, restriction })
}

/// `sps` (one NAL unit without its start code) rewritten so a decoder outputs every picture at
/// once. `None` when nothing has to change, or when the SPS is interlaced, announces reordering
/// itself, or cannot be parsed (then the stream is passed on untouched).
pub fn low_delay(sps: &[u8]) -> Option<Vec<u8>> {
    if sps.first()? & 0x1F != 7 {
        return None;
    }
    let rbsp = unescape(sps);
    let p = parse(&rbsp)?;
    let wanted = (p.refs + 1).min(MAX_DPB);
    let mut v = match p.restriction {
        Some(v) if v[5] > 0 || v[6] >= wanted => return None,
        Some(v) => v,
        None => [1, 0, 0, 16, 16, 0, 0],
    };
    v[6] = v[6].max(wanted);
    let mut w = Writer::default();
    let mut r = Reader { data: &rbsp, pos: 0 };
    for _ in 0..p.keep {
        w.bit(r.bit()?);
    }
    if p.no_vui {
        w.bit(1);
        // No aspect ratio, overscan, video signal type, chroma location, timing, HRDs, pic_struct.
        w.bits(0, 8);
    }
    w.bit(1);
    w.bit(v[0]);
    for x in &v[1..] {
        w.ue(*x);
    }
    Some(escape(&w.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Baseline 1080x2400 SPS as the companion's encoder writes it (`poc` type, refs, restriction).
    fn sample(poc: u32, refs: u32, vui: bool, restriction: Option<(u32, u32)>) -> Vec<u8> {
        let mut w = Writer::default();
        w.bits(0x67, 8);
        w.bits(66, 8);
        w.bits(0xC0, 8);
        w.bits(40, 8);
        w.ue(0);
        w.ue(0);
        w.ue(poc);
        if poc == 0 {
            w.ue(4);
        }
        w.ue(refs);
        w.bit(0);
        w.ue(67);
        w.ue(149);
        w.bit(1);
        w.bit(1);
        w.bit(1);
        for c in [0, 4, 0, 0] {
            w.ue(c);
        }
        w.bit(u32::from(vui));
        if vui {
            w.bits(0, 2);
            // Video signal type with a colour description (BT.709, limited).
            w.bit(1);
            w.bits(5, 3);
            w.bit(0);
            w.bit(1);
            w.bits(0x01_01_01, 24);
            w.bit(0);
            // Timing info: zeros force emulation prevention bytes.
            w.bit(1);
            w.bits(1, 32);
            w.bits(120, 32);
            w.bit(0);
            w.bits(0, 3);
            w.bit(u32::from(restriction.is_some()));
            if let Some((reorder, buffering)) = restriction {
                w.bit(1);
                for x in [2, 1, 9, 8, reorder, buffering] {
                    w.ue(x);
                }
            }
        }
        escape(&w.finish())
    }

    fn restriction_of(sps: &[u8]) -> Option<[u32; 7]> {
        parse(&unescape(sps)).and_then(|p| p.restriction)
    }

    #[test]
    fn adds_the_missing_restriction() {
        for poc in [0, 2] {
            for vui in [false, true] {
                let s = sample(poc, 1, vui, None);
                let out = low_delay(&s).expect("rewritten");
                let v = restriction_of(&out).expect("restriction");
                assert_eq!((v[5], v[6]), (0, 2), "poc {poc} vui {vui}");
                // Stable: the result needs no second pass.
                assert!(low_delay(&out).is_none());
            }
        }
    }

    #[test]
    fn makes_room_for_one_more_picture_and_keeps_the_rest() {
        let out = low_delay(&sample(2, 1, true, Some((0, 1)))).expect("rewritten");
        assert_eq!(restriction_of(&out), Some([1, 2, 1, 9, 8, 0, 2]));
        // Everything before the restriction is untouched.
        let (a, b) = (unescape(&sample(2, 1, true, Some((0, 1)))), unescape(&out));
        let keep = parse(&a).expect("parsed").keep;
        assert_eq!(a[..keep / 8], b[..keep / 8]);
    }

    #[test]
    fn leaves_other_streams_alone() {
        assert!(low_delay(&sample(2, 1, true, Some((0, 2)))).is_none(), "already has room");
        assert!(low_delay(&sample(0, 4, true, Some((2, 4)))).is_none(), "announces B-frames");
        assert!(low_delay(&[0x68, 0xCE, 0x3C]).is_none(), "a PPS");
        assert!(low_delay(&[]).is_none());
        // Truncated anywhere: never a panic, never a broken rewrite.
        let s = sample(0, 1, true, None);
        for n in 0..s.len().saturating_sub(4) {
            let _ = low_delay(&s[..n]);
        }
    }

    #[test]
    fn escaping_round_trips() {
        let raw = [0x67, 0, 0, 0, 0, 0, 1, 0, 0, 3, 7];
        let e = escape(&raw);
        assert!(!e.windows(3).any(|w| w[0] == 0 && w[1] == 0 && w[2] < 3));
        assert_eq!(unescape(&e), raw);
    }

    #[test]
    fn rewrites_the_probe_clip() {
        let clip = include_bytes!("clips/probe.h264");
        let nals = crate::wireless_video::annexb::split(clip);
        let sps = nals.iter().find(|n| n.type_code() == 7).expect("sps");
        // x264 declares no reordering but leaves no spare slot.
        let out = low_delay(sps.bytes()).expect("rewritten");
        assert_eq!(restriction_of(&out).map(|v| (v[5], v[6])), Some((0, 2)));
    }
}
