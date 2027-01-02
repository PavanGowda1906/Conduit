//! Where Home puts its parts and how large they are: the same rules and numbers as the Mac app's
//! `HomeLayout.swift`, with the same test cases, so both apps stand alike in the same window.

use crate::ui::now_playing::Style;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Player {
    Top,
    Side,
    /// Nothing playing: nothing in that place, or one slim row while the phone's sound plays here.
    SlimTop,
    SlimSide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alerts {
    /// Side by side under the rest.
    Row,
    /// In the side column, while the player leaves it free.
    Side,
    Stack,
}

/// Where Home's parts go for a style, a content width, and whether something is playing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrangement {
    pub player: Player,
    pub tile_columns: u32,
    pub alerts: Alerts,
    /// Width of the side column; none without one.
    pub side_width: Option<f64>,
}

/// Below this width everything stacks.
pub const TWO_COLUMN_WIDTH: f64 = 820.0;
pub const HEADER_HEIGHT: f64 = 68.0;
const MAX_PLAYER_HEIGHT: f64 = 252.0;
/// What the wide player's content needs.
const MIN_PLAYER_HEIGHT: f64 = 238.0;
pub const MIN_TALL_PLAYER_HEIGHT: f64 = 320.0;
pub const SECTION_SPACING: f64 = 18.0;
const TILE_HEIGHT: f64 = 68.0;
const TILE_SPACING: f64 = 12.0;
/// "Quick Controls" with the space under it.
const SECTION_TITLE_HEIGHT: f64 = 33.0;
pub const TOP_PADDING: f64 = 8.0;
const QUICK_CONTROLS: u32 = 6;
/// Bottom edge of the window to the top of the navigation pill.
const PILL_TOP_INSET: f64 = 74.0;
/// Kept free above the pill.
const PILL_GAP: f64 = 3.0;

fn tiles_height(columns: u32) -> f64 {
    let rows = f64::from(QUICK_CONTROLS.div_ceil(columns));
    rows * TILE_HEIGHT + (rows - 1.0) * TILE_SPACING
}

impl Arrangement {
    pub fn new(style: Style, width: f64, has_media: bool) -> Arrangement {
        let wide = width >= TWO_COLUMN_WIDTH;
        if style == Style::Side && wide {
            Arrangement {
                player: if has_media { Player::Side } else { Player::SlimSide },
                tile_columns: 2,
                alerts: if has_media { Alerts::Row } else { Alerts::Side },
                side_width: Some((width * 0.385).clamp(350.0, 430.0)),
            }
        } else {
            Arrangement {
                player: if has_media { Player::Top } else { Player::SlimTop },
                tile_columns: if wide { 3 } else { 2 },
                alerts: if wide { Alerts::Row } else { Alerts::Stack },
                side_width: None,
            }
        }
    }
}

// `viewport` is the height of the scrolled area: the window without its header.

/// The wide player gives up a little height in a small window, for the controls under it.
pub fn player_height(viewport: f64) -> f64 {
    let rest = TOP_PADDING + HEADER_HEIGHT + 2.0 * SECTION_SPACING + SECTION_TITLE_HEIGHT + tiles_height(3);
    (viewport - PILL_TOP_INSET - PILL_GAP - rest).clamp(MIN_PLAYER_HEIGHT, MAX_PLAYER_HEIGHT)
}

/// The most the tall player may take, so its buttons stay above the pill.
pub fn tall_player_height(viewport: f64) -> f64 {
    let rest = TOP_PADDING + HEADER_HEIGHT + SECTION_SPACING + PILL_TOP_INSET + TILE_SPACING;
    (viewport - rest).max(MIN_TALL_PLAYER_HEIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SLIM_PLAYER_HEIGHT: f64 = 64.0;

    /// Bottom of the quick controls from the top of the scrolled area, with no banner or call above.
    fn quick_controls_bottom(a: &Arrangement, viewport: f64) -> f64 {
        let above = match a.player {
            Player::Top => player_height(viewport) + SECTION_SPACING,
            Player::SlimTop => SLIM_PLAYER_HEIGHT + SECTION_SPACING,
            Player::Side | Player::SlimSide => 0.0,
        };
        TOP_PADDING + HEADER_HEIGHT + SECTION_SPACING + above + SECTION_TITLE_HEIGHT + tiles_height(a.tile_columns)
    }

    #[test]
    fn across_puts_the_player_on_top() {
        let a = Arrangement::new(Style::Across, 1064.0, true);
        assert_eq!((a.player, a.tile_columns, a.alerts, a.side_width), (Player::Top, 3, Alerts::Row, None));
    }

    #[test]
    fn side_puts_a_tall_player_at_the_side() {
        let a = Arrangement::new(Style::Side, 1064.0, true);
        assert_eq!((a.player, a.tile_columns, a.alerts), (Player::Side, 2, Alerts::Row));
        assert!(a.side_width.is_some_and(|w| (350.0..=430.0).contains(&w)));
    }

    /// Nothing playing is the usual state: no big empty card in either layout.
    #[test]
    fn with_nothing_playing_the_player_is_slim_and_the_rest_moves_up() {
        assert_eq!(Arrangement::new(Style::Across, 1064.0, false).player, Player::SlimTop);
        let side = Arrangement::new(Style::Side, 1064.0, false);
        assert_eq!((side.player, side.alerts), (Player::SlimSide, Alerts::Side));
        assert!(side.side_width.is_some());
    }

    #[test]
    fn a_narrow_window_stacks_both_styles_the_same_way() {
        for media in [true, false] {
            let a = Arrangement::new(Style::Across, 700.0, media);
            assert_eq!(a, Arrangement::new(Style::Side, 700.0, media));
            assert_eq!((a.tile_columns, a.alerts, a.side_width), (2, Alerts::Stack, None));
        }
    }

    /// The Mac's window sizes, with this app's header in place of the title bar.
    #[test]
    fn the_quick_controls_end_above_the_pill_without_scrolling() {
        let header = f64::from(crate::design::widgets::shell::HEADER_H);
        for (width, height) in [(960.0, 650.0), (1120.0, 740.0), (1120.0, 780.0), (1600.0, 1000.0)] {
            let viewport = height - header;
            for style in Style::ALL {
                for media in [true, false] {
                    let a = Arrangement::new(style, width - 56.0, media);
                    let bottom = quick_controls_bottom(&a, viewport);
                    assert!(bottom < viewport - PILL_TOP_INSET, "{style:?} {width} {media}: {bottom}");
                }
            }
        }
    }

    #[test]
    fn the_wide_player_only_shrinks_in_a_small_window() {
        for (viewport, height) in [(708.0, 252.0), (2000.0, 252.0), (608.0, 238.0), (0.0, 238.0)] {
            assert_eq!(player_height(viewport), height, "{viewport}");
        }
    }

    /// The tall player's buttons must never start out behind the navigation pill.
    #[test]
    fn the_tall_player_ends_above_the_pill() {
        for viewport in [608.0, 708.0, 968.0] {
            let top = TOP_PADDING + HEADER_HEIGHT + SECTION_SPACING;
            assert!(top + tall_player_height(viewport) < viewport - PILL_TOP_INSET, "{viewport}");
        }
        assert_eq!(tall_player_height(0.0), MIN_TALL_PLAYER_HEIGHT);
    }
}
