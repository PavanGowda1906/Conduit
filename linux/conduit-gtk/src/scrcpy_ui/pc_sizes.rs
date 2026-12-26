//! The desktop sizes PC Mode offers next to "Match Screen": the Mac's five in its order
//! (`UI/MirrorCameraView.swift`), then the ones only Linux has.

use conduit_scrcpy::pcmode::Resolution;

/// Width, height, dpi.
pub const FIXED: [(u32, u32, u32); 9] = [
    (1920, 1080, 160),
    (1920, 1080, 240),
    (2560, 1440, 280),
    (2560, 1440, 200),
    (1280, 720, 160),
    (1280, 800, 120),
    (1920, 1080, 140),
    (2560, 1440, 180),
    (3840, 2160, 240),
];

/// What can be chosen. A size set by hand in the settings file comes last.
pub fn choices(current: Resolution) -> Vec<Resolution> {
    let mut v = vec![Resolution::MatchScreen];
    v.extend(FIXED.map(|(width, height, dpi)| Resolution::Fixed { width, height, dpi }));
    if !v.contains(&current) {
        v.push(current);
    }
    v
}

/// `matched`: width, height and dpi that "Match Screen" gives here, when that is known.
pub fn label(r: Resolution, matched: Option<(u32, u32, u32)>) -> String {
    let size = |(w, h, d): (u32, u32, u32)| format!("{w} × {h} · {d} dpi");
    match r {
        Resolution::MatchScreen => matched.map_or_else(|| "Match Screen".to_owned(), |m| format!("Match Screen · {}", size(m))),
        Resolution::Fixed { width, height, dpi } => size((width, height, dpi)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_macs_five_come_first_in_its_words() {
        let all: Vec<String> = choices(Resolution::MatchScreen).into_iter().map(|r| label(r, Some((1920, 1024, 120)))).collect();
        assert_eq!(
            all[..6],
            [
                "Match Screen · 1920 × 1024 · 120 dpi",
                "1920 × 1080 · 160 dpi",
                "1920 × 1080 · 240 dpi",
                "2560 × 1440 · 280 dpi",
                "2560 × 1440 · 200 dpi",
                "1280 × 720 · 160 dpi",
            ]
        );
        assert_eq!(label(Resolution::MatchScreen, None), "Match Screen");
    }

    #[test]
    fn saved_sizes_stay_what_they_were() {
        // The four of earlier versions, with the density they were saved with.
        for (width, height, dpi) in [(1280, 800, 120), (1920, 1080, 140), (2560, 1440, 180), (3840, 2160, 240)] {
            let r = Resolution::Fixed { width, height, dpi };
            assert_eq!(choices(r).len(), FIXED.len() + 1);
            assert_eq!(choices(r).iter().filter(|c| **c == r).count(), 1);
        }
        let own = Resolution::Fixed { width: 1000, height: 1000, dpi: 160 };
        assert_eq!(choices(own).last(), Some(&own));
        assert_eq!(label(own, None), "1000 × 1000 · 160 dpi");
    }
}
