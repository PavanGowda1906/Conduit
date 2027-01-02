//! Where pop-ups go. Physical pixels throughout.

use super::Corner;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// Newest first, away from the corner. `None` for a card that no longer fits.
pub fn stack(work: Rect, corner: Corner, sizes: &[(i32, i32)], margin: i32, gap: i32) -> Vec<Option<Rect>> {
    let mut used = margin;
    sizes
        .iter()
        .map(|&(w, h)| {
            if used + h + margin > work.h && used > margin {
                return None;
            }
            let x = match corner {
                Corner::TopCenter => work.x + (work.w - w) / 2,
                Corner::TopRight | Corner::BottomRight => work.x + work.w - margin - w,
            };
            let y = if corner == Corner::BottomRight { work.y + work.h - used - h } else { work.y + used };
            used += h + gap;
            Some(Rect { x: x.max(work.x), y: y.max(work.y), w, h })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Rect = Rect { x: -1920, y: 40, w: 1920, h: 400 };

    #[test]
    fn cards_stack_away_from_their_corner_on_any_monitor() {
        let sizes = [(300, 100), (300, 120)];
        let at = |c| stack(WORK, c, &sizes, 16, 10).into_iter().flatten().map(|r| (r.x, r.y)).collect::<Vec<_>>();
        assert_eq!(at(Corner::TopRight), [(-316, 56), (-316, 166)]);
        assert_eq!(at(Corner::BottomRight), [(-316, 324), (-316, 194)]);
        assert_eq!(at(Corner::TopCenter), [(-1110, 56), (-1110, 166)]);
    }

    #[test]
    fn what_does_not_fit_is_left_out_but_the_newest_always_shows() {
        assert_eq!(stack(WORK, Corner::TopRight, &[(300, 300), (300, 100)], 16, 10)[1], None);
        let tall = stack(WORK, Corner::BottomRight, &[(300, 900)], 16, 10)[0].expect("shown");
        assert_eq!(tall.y, WORK.y, "its top stays on the screen");
    }
}
