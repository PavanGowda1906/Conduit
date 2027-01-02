//! The bitmap layout of the Windows clipboard (`CF_DIBV5`: a BITMAPV5HEADER and the pixels).
//!
//! With `BI_BITFIELDS` programs disagree whether the three colour masks are repeated between the
//! header and the pixels. The `image` crate always expects them, so through arboard such pictures
//! fail or come out shifted. We write `BI_RGB`, like Chromium, where the question does not arise,
//! and read both forms.

const HEADER: usize = 124;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;
const RED: u32 = 0x00ff_0000;
const GREEN: u32 = 0x0000_ff00;
const BLUE: u32 = 0x0000_00ff;
const ALPHA: u32 = 0xff00_0000;
/// `LCS_sRGB` and `LCS_GM_IMAGES` of wingdi.h.
const SRGB: u32 = 0x7352_4742;
const INTENT_IMAGES: u32 = 4;

/// 32-bit with alpha, bottom row first (Word can't paste the other order). `None` unless `rgba`
/// holds exactly `width * height` pixels.
pub fn encode(width: usize, height: usize, rgba: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (i32::try_from(width).ok()?, i32::try_from(height).ok()?);
    if w == 0 || h == 0 || width.checked_mul(height)?.checked_mul(4)? != rgba.len() {
        return None;
    }
    let mut out = Vec::with_capacity(HEADER + rgba.len());
    let mut put = |v: u32| out.extend_from_slice(&v.to_le_bytes());
    put(HEADER as u32);
    put(w as u32);
    put(h as u32);
    put(1 | 32 << 16); // one plane, 32 bits
    put(BI_RGB);
    put(u32::try_from(rgba.len()).ok()?);
    for _ in 0..4 {
        put(0); // resolution, palette
    }
    for v in [RED, GREEN, BLUE, ALPHA, SRGB] {
        put(v);
    }
    for _ in 0..12 {
        put(0); // end points and gamma, unused for sRGB
    }
    put(INTENT_IMAGES);
    for _ in 0..3 {
        put(0); // no colour profile
    }
    for row in rgba.chunks_exact(width * 4).rev() {
        for [r, g, b, a] in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[*b, *g, *r, *a]);
        }
    }
    Some(out)
}

/// Width, height and RGBA of an uncompressed 24- or 32-bit picture of at most `max` bytes of
/// RGBA; `None` for anything else.
pub fn decode(dib: &[u8], max: usize) -> Option<(usize, usize, Vec<u8>)> {
    let int = |at: usize| Some(u32::from_le_bytes(dib.get(at..at + 4)?.try_into().ok()?));
    if int(0)? as usize != HEADER {
        return None;
    }
    let (w, h) = (int(4)? as i32, int(8)? as i32);
    let (width, height) = (usize::try_from(w).ok()?, h.unsigned_abs() as usize);
    let size = width.checked_mul(height)?.checked_mul(4)?;
    if size == 0 || size > max {
        return None;
    }
    let (bits, compression) = (int(12)? >> 16, int(16)?);
    let masks = [int(40)?, int(44)?, int(48)?];
    let bytes = match (bits, compression) {
        (24, BI_RGB) => 3,
        (32, BI_RGB) => 4,
        (32, BI_BITFIELDS) if masks == [RED, GREEN, BLUE] => 4,
        _ => return None,
    };
    let mut start = HEADER.checked_add((int(32)? as usize).checked_mul(4)?)?;
    // Repeated masks, when they are there. As pixels they would be see-through pure red, green
    // and blue in a row, which no real picture starts with.
    if compression == BI_BITFIELDS && [int(start), int(start + 4), int(start + 8)] == masks.map(Some) {
        start += 12;
    }
    let stride = (width * bytes).div_ceil(4) * 4;
    let pixels = dib.get(start..start.checked_add(stride.checked_mul(height)?)?)?;
    let mut out = Vec::with_capacity(size);
    let mut add_row = |row: &[u8]| {
        for px in row[..width * bytes].chunks_exact(bytes) {
            out.extend_from_slice(&[px[2], px[1], px[0], px.get(3).copied().unwrap_or(255)]);
        }
    };
    if h > 0 {
        pixels.chunks_exact(stride).rev().for_each(&mut add_row);
    } else {
        pixels.chunks_exact(stride).for_each(&mut add_row);
    }
    // No alpha mask, or every pixel see-through: the program did not fill in the alpha byte.
    let alpha_used = bytes == 4 && int(52)? == ALPHA && out.iter().skip(3).step_by(4).any(|a| *a != 0);
    if !alpha_used {
        out.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    Some((width, height, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RGBA: [u8; 24] = [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 255, 10, 20, 30, 255, 1, 2, 3, 0, 9, 8, 7, 255];

    fn set(dib: &mut [u8], at: usize, v: u32) {
        dib[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    #[test]
    fn roundtrips() {
        let dib = encode(2, 3, &RGBA).expect("encode");
        assert_eq!(dib.len(), HEADER + RGBA.len());
        assert_eq!(dib[HEADER..HEADER + 4], [3, 2, 1, 0], "the last row comes first, as BGRA");
        assert_eq!(decode(&dib, 24), Some((2, 3, RGBA.to_vec())));
        assert_eq!(decode(&dib, 23), None, "too large");
        // The clipboard may round the size up.
        assert_eq!(decode(&[&dib[..], &[0; 9]].concat(), 24), Some((2, 3, RGBA.to_vec())));
        assert_eq!(decode(&dib[..dib.len() - 1], 24), None);
        assert_eq!(encode(2, 2, &RGBA), None);
        assert_eq!(encode(0, 0, &[]), None);
    }

    #[test]
    fn reads_bitfields_with_and_without_repeated_masks() {
        let mut dib = encode(2, 3, &RGBA).expect("encode");
        set(&mut dib, 16, BI_BITFIELDS);
        assert_eq!(decode(&dib, 24), Some((2, 3, RGBA.to_vec())));
        let masks: Vec<u8> = [RED, GREEN, BLUE].iter().flat_map(|m| m.to_le_bytes()).collect();
        let repeated = [&dib[..HEADER], &masks, &dib[HEADER..]].concat();
        assert_eq!(decode(&repeated, 24), Some((2, 3, RGBA.to_vec())));
        set(&mut dib, 40, BLUE);
        assert_eq!(decode(&dib, 24), None, "unknown colour order");
    }

    #[test]
    fn reads_top_down_opaque_and_24_bit_pictures() {
        let mut dib = encode(2, 3, &RGBA).expect("encode");
        set(&mut dib, 8, -3i32 as u32);
        set(&mut dib, 52, 0);
        let (_, _, got) = decode(&dib, 24).expect("top-down");
        assert_eq!(got[..4], [1, 2, 3, 255], "rows as stored, and no alpha mask means opaque");

        let mut dib = encode(1, 2, &[1, 2, 3, 9, 4, 5, 6, 9]).expect("encode");
        set(&mut dib, 12, 1 | 24 << 16);
        // Two rows of one BGR pixel, each padded to four bytes.
        dib[HEADER..].copy_from_slice(&[6, 5, 4, 0, 3, 2, 1, 0]);
        assert_eq!(decode(&dib, 8), Some((1, 2, vec![1, 2, 3, 255, 4, 5, 6, 255])));
    }

    #[test]
    fn refuses_nonsense_sizes() {
        let good = encode(2, 3, &RGBA).expect("encode");
        for (at, v) in [(0, 40), (4, 0), (4, u32::MAX), (4, i32::MAX as u32), (8, 0), (8, 1 << 31), (32, u32::MAX), (16, 1)] {
            let mut dib = good.clone();
            set(&mut dib, at, v);
            assert_eq!(decode(&dib, 1 << 26), None, "{at} {v}");
        }
        assert_eq!(decode(&good[..50], 24), None);
        assert_eq!(decode(&[], 24), None);
    }
}
