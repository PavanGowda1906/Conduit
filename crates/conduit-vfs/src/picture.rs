//! Whether a picture has arrived to its end. While a camera writes over a file, Android can go on naming an old size
//! for it, and every program opens half a photo without a word.

/// `true` for a whole JPEG, PNG, WebP or HEIC, and for everything that is none of them.
pub fn is_whole(bytes: &[u8]) -> bool {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => jpeg(bytes).is_some(),
        [0x89, b'P', b'N', b'G', ..] => bytes.windows(8).rev().take(16).any(|w| w == b"IEND\xAE\x42\x60\x82"),
        [b'R', b'I', b'F', b'F', a, b, c, d, b'W', b'E', b'B', b'P', ..] => {
            bytes.len() as u64 >= u64::from(u32::from_le_bytes([*a, *b, *c, *d])) + 8
        }
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => boxes(bytes).is_some(),
        _ => true,
    }
}

/// `Some` once the end mark of the first picture is reached. What follows it (a brightness map, a short film) and the
/// small picture inside the header have marks of their own.
fn jpeg(b: &[u8]) -> Option<()> {
    let mut at = 2;
    loop {
        // Between two marks: picture data, where 0xFF is never followed by one.
        while *b.get(at)? != 0xFF {
            at += 1;
        }
        match *b.get(at + 1)? {
            0xD9 => return Some(()),
            0xFF => at += 1,
            0x00 | 0x01 | 0xD0..=0xD8 => at += 2,
            _ => at += 2 + usize::from(u16::from_be_bytes([*b.get(at + 2)?, *b.get(at + 3)?])).max(2),
        }
    }
}

/// `Some` when the outer boxes of a HEIC end where the file does.
fn boxes(b: &[u8]) -> Option<()> {
    let mut at = 0usize;
    while at < b.len() {
        let head = b.get(at..at + 8)?;
        let size = match u32::from_be_bytes([head[0], head[1], head[2], head[3]]) {
            0 => return Some(()), // up to the end, wherever that is
            1 => usize::try_from(u64::from_be_bytes(b.get(at + 8..at + 16)?.try_into().ok()?)).ok()?,
            n => n as usize,
        };
        at = at.checked_add(size.max(8))?;
    }
    (at == b.len()).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<(&'static str, Vec<u8>)> {
        let small = [0xFF, 0xD8, 0xFF, 0xD9]; // a picture inside the header, with an end mark of its own
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 6];
        jpeg.extend_from_slice(&small);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 4, 1, 2]);
        jpeg.extend_from_slice(&[7, 0xFF, 0x00, 0xD9, 8, 0xFF, 0xD0, 9, 0xFF, 0xD9]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(b"datadatadata\0\0\0\0IEND\xae\x42\x60\x82");
        let mut webp = b"RIFF\x0c\0\0\0WEBP".to_vec();
        webp.extend_from_slice(b"12345678");
        let mut heic = b"\0\0\0\x0cftypheic".to_vec();
        heic.extend_from_slice(b"\0\0\0\x0emdat123456");
        vec![("jpeg", jpeg), ("png", png), ("webp", webp), ("heic", heic)]
    }

    #[test]
    fn only_a_whole_picture_is_one() {
        for (kind, whole) in samples() {
            assert!(is_whole(&whole), "{kind}");
            for end in 13..whole.len() - 1 {
                assert!(!is_whole(&whole[..end]), "{kind} cut to {end} of {}", whole.len());
            }
        }
    }

    #[test]
    fn a_film_behind_the_photo_does_not_matter() {
        let (_, mut jpeg) = samples().remove(0);
        jpeg.extend_from_slice(b"\0\0\0\x18ftypmp42 and so on");
        assert!(is_whole(&jpeg));
    }

    #[test]
    fn everything_else_is_let_through() {
        for other in [&b""[..], b"some text", b"\xFF\xD8", b"%PDF-1.7"] {
            assert!(is_whole(other));
        }
    }
}
