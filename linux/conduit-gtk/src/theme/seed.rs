//! One colour out of a picture (the Mac's `MonetSeedExtractor`): what the theme follows while it takes its colours
//! from the wallpaper or from what is playing.

use super::color::Rgb;
use super::roles::{roles_from_seed, ThemeRoles};
use crate::design::backdrop::{downscale, Pixels};
use std::f64::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seed {
    pub hue: f64,
    pub saturation: f64,
}

impl Seed {
    /// The hue most of the picture's colour has, muted. `None` for a picture without enough colour.
    pub fn from_pixels(p: &Pixels) -> Option<Seed> {
        let small = downscale(p, 16, 16);
        let (mut sin, mut cos, mut weight, mut saturation) = (0.0, 0.0, 0.0, 0.0);
        for px in small.rgba.as_chunks::<4>().0 {
            let [r, g, b] = [px[0], px[1], px[2]].map(|c| f64::from(c) / 255.0);
            let (hue, sat, val) = Rgb::new(r, g, b).hsb();
            if sat <= 0.14 || val <= 0.15 || val >= 0.94 {
                continue;
            }
            let w = sat * (0.5 + 0.5 * val);
            sin += (hue * TAU).sin() * w;
            cos += (hue * TAU).cos() * w;
            saturation += sat * w;
            weight += w;
        }
        (weight > 0.0).then(|| Seed {
            hue: (sin.atan2(cos) / TAU).rem_euclid(1.0),
            saturation: (saturation / weight * 0.58).clamp(0.24, 0.44),
        })
    }

    pub fn color(self) -> Rgb {
        Rgb::from_hsb(self.hue, self.saturation, 0.96)
    }

    pub fn roles(self, is_dark: bool) -> ThemeRoles {
        roles_from_seed(self.color(), is_dark)
    }
}

#[cfg(test)]
mod tests {
    //! The cases of `ThemeEngineTests.swift`.
    use super::*;

    fn picture(color: impl Fn(usize) -> [u8; 3]) -> Pixels {
        let mut p = Pixels::new(16, 16);
        for (i, px) in p.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[..3].copy_from_slice(&color(i));
        }
        p
    }

    #[test]
    fn a_blue_picture_gives_its_blue_and_a_grey_one_nothing() {
        let seed = Seed::from_pixels(&picture(|_| [40, 90, 200])).expect("a seed");
        let blue = Rgb::new(40.0 / 255.0, 90.0 / 255.0, 200.0 / 255.0).hsb().0;
        assert!((seed.hue - blue).abs() < 0.01);
        assert!((0.24..=0.44).contains(&seed.saturation));
        assert_eq!(Seed::from_pixels(&picture(|_| [128; 3])), None);
        assert_eq!(Seed::from_pixels(&picture(|_| [0; 3])), None);
    }

    /// Red lies at both ends of the hue circle: its middle is red, not cyan.
    #[test]
    fn reds_on_both_sides_of_the_circle_stay_red() {
        let seed = Seed::from_pixels(&picture(|i| if i % 2 == 0 { [200, 40, 60] } else { [200, 60, 40] })).expect("a seed");
        assert!(seed.hue < 0.05 || seed.hue > 0.95, "{}", seed.hue);
    }

    #[test]
    fn its_theme_has_the_same_hue_and_readable_text() {
        for hue in [0.0, 0.1, 0.33, 0.6, 0.85] {
            for dark in [true, false] {
                let r = Seed { hue, saturation: 0.4 }.roles(dark);
                assert_eq!(r.is_dark, dark);
                assert!(r.on_surface.contrast(r.surface_container_high) >= 4.5);
                assert!(r.on_primary_container.contrast(r.primary_container) >= 4.5);
            }
        }
    }
}
