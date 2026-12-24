//! Colours and sizes: Pixel OS (Material 3 Expressive) colours on the desktop layout.

use std::fmt::Write;

/// Colours as 0xRRGGBB; the translucent ones carry their alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub bg: u32,
    pub side: u32,
    pub card: u32,
    /// A surface above a card: popovers, toolbar capsules.
    pub raised: u32,
    pub ctl: u32,
    /// What is chosen (page, segment, toggle), and the text on it.
    pub seg: u32,
    pub on_seg: u32,
    pub ink: u32,
    pub mut_ink: u32,
    /// The primary colour: main action, switches, choices; and the text on it.
    pub blue: u32,
    pub on_blue: u32,
    pub link: u32,
    /// Bars and slider fill.
    pub fill: u32,
    pub green: u32,
    pub orange: u32,
    pub red: u32,
    pub track: u32,
    /// The ink at an alpha: hairlines, a hovered row.
    pub line: f64,
    pub hover: f64,
    pub glass: u32,
    pub shadow: f64,
}

pub const DARK: Palette = Palette {
    dark: true,
    bg: 0x111318,
    side: 0x191C20,
    card: 0x1D2024,
    raised: 0x282A2F,
    ctl: 0x33353A,
    seg: 0x3E4759,
    on_seg: 0xDAE2F9,
    ink: 0xE2E2E9,
    mut_ink: 0xC4C6D0,
    blue: 0xA8C7FA,
    on_blue: 0x062E6F,
    link: 0xA8C7FA,
    fill: 0xA8C7FA,
    green: 0x8FD8A8,
    orange: 0xFFB77C,
    red: 0xFFB4AB,
    track: 0x3A3D44,
    line: 0.07,
    hover: 0.08,
    glass: 0x282A2F,
    shadow: 0.30,
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: 0xF9F9FF,
    side: 0xEFF0F8,
    card: 0xEDEDF4,
    raised: 0xFFFFFF,
    ctl: 0xDFE0E8,
    seg: 0xD6E2FF,
    on_seg: 0x001B3E,
    ink: 0x191C20,
    mut_ink: 0x44474E,
    blue: 0x0B57D0,
    on_blue: 0xFFFFFF,
    link: 0x0B57D0,
    fill: 0x0B57D0,
    green: 0x1E7E45,
    orange: 0x9A5200,
    red: 0xBA1A1A,
    track: 0xCFD1DA,
    line: 0.07,
    hover: 0.07,
    glass: 0xE4E5EE,
    shadow: 0.14,
};

/// Width of the sidebar.
pub const SIDEBAR_W: i32 = 220;
/// Height of the toolbar.
pub const TOOLBAR_H: i32 = 60;
/// Space left and right of a page's content; a narrow window uses [`GUTTER_NARROW`].
pub const GUTTER: i32 = 24;
pub const GUTTER_NARROW: i32 = 18;
/// Space between the parts of a page.
pub const GAP: i32 = 16;
/// Radius of cards and lists, of fields.
pub const RADIUS_CARD: i32 = 24;
pub const RADIUS_FIELD: i32 = 16;
/// Up to this window width the sidebar lies over the page.
pub const NARROW_W: f64 = 860.0;
/// Widest content of a page.
pub const CONTENT_W: i32 = 1240;
/// Widest settings column.
pub const SETTINGS_W: i32 = 820;

fn rgb(c: u32) -> (u32, u32, u32) {
    (c >> 16 & 255, c >> 8 & 255, c & 255)
}

pub fn rgba(c: u32, a: f64) -> String {
    let (r, g, b) = rgb(c);
    format!("rgba({r},{g},{b},{:.3})", a.clamp(0.0, 1.0))
}

impl Palette {
    pub fn of(dark: bool) -> Palette {
        if dark { DARK } else { LIGHT }
    }

    /// `@define-color mac_*` for every token.
    pub fn css_colors(&self) -> String {
        let over = self.ink;
        let mut s = String::new();
        let solid = [
            ("bg", self.bg), ("side", self.side), ("card", self.card), ("raised", self.raised), ("ctl", self.ctl),
            ("seg", self.seg), ("sel", self.seg), ("on_sel", self.on_seg), ("on_blue", self.on_blue),
            ("ink", self.ink), ("mut", self.mut_ink), ("blue", self.blue), ("link", self.link), ("fill", self.fill),
            ("green", self.green), ("orange", self.orange), ("red", self.red), ("track", self.track),
        ];
        for (n, c) in solid {
            let _ = writeln!(s, "@define-color mac_{n} #{c:06X};");
        }
        let clear = [
            ("line", rgba(over, self.line)),
            ("hover", rgba(over, self.hover)),
            ("press", rgba(over, self.hover * 1.8)),
            ("glass", rgba(self.glass, 1.0)),
            ("edge", rgba(0xFFFFFF, 0.0)),
            ("shadow", rgba(0, self.shadow)),
        ];
        for (n, c) in clear {
            let _ = writeln!(s, "@define-color mac_{n} {c};");
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: u32) -> f64 {
        let f = |v: u32| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let (r, g, b) = rgb(c);
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_on_every_surface() {
        for p in [DARK, LIGHT] {
            for s in [p.bg, p.side, p.card, p.ctl] {
                assert!(contrast(p.ink, s) >= 7.0, "{s:06X}");
                assert!(contrast(p.mut_ink, s) >= 4.5, "{s:06X}: {}", contrast(p.mut_ink, s));
            }
            for s in [p.bg, p.card] {
                assert!(contrast(p.link, s) >= 4.5, "{s:06X}");
            }
            assert!(contrast(p.on_blue, p.blue) >= 4.5);
            assert!(contrast(p.on_seg, p.seg) >= 4.5);
            assert!(contrast(p.ink, p.raised) >= 7.0);
        }
    }

    #[test]
    fn colours_are_written_for_css() {
        assert_eq!(rgba(0x0B6BE0, 0.5), "rgba(11,107,224,0.500)");
        assert!(DARK.css_colors().contains("@define-color mac_blue #A8C7FA;"));
    }
}
