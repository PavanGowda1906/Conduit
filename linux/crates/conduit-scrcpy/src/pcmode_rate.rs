//! The PC Mode stream's bit rate: a pure function of pixels, frame rate, codec and route, and a
//! controller that lowers it while the link cannot keep up. No I/O and no clock reads.
//!
//! ```
//! use conduit_scrcpy::config::{route::Route, VideoCodec};
//! use conduit_scrcpy::pcmode_rate::{bit_rate, LinkSample, RateControl};
//! let start = bit_rate(2560, 1400, 60, VideoCodec::H264, Route::Usb);
//! let mut control = RateControl::new(start);
//! // About once a second, from the engine's counters:
//! let sample = LinkSample { received: 60, dropped: 0, delay_ms: 20 };
//! if let Some(_next) = control.observe(sample, std::time::Instant::now()) { /* apply it */ }
//! ```

use std::time::{Duration, Instant};

use crate::config::route::{Route, BRIDGE_MAX_BIT_RATE};
use crate::config::VideoCodec;

/// 1920x1080 at 60 fps, H.264, over USB: text stays sharp while windows move.
const REFERENCE_RATE: f64 = 16_000_000.0;
const REFERENCE_PIXELS: f64 = 1920.0 * 1080.0;
const REFERENCE_FPS: f64 = 60.0;

/// Below this, text smears on every scroll whatever the size.
pub const MIN_BIT_RATE: u32 = 2_000_000;
/// More than this costs decode time and USB 2.0 headroom without a visible gain.
pub const USB_MAX_BIT_RATE: u32 = 50_000_000;

/// Bits per second for a `width` x `height` display, rounded to 100 kbit/s.
///
/// It grows slower than the pixel count (a larger desktop has more flat area) and than the frame
/// rate (frames closer in time differ less). H.265 needs about a third less for the same picture.
/// The encrypted Wi-Fi bridge gets 40% of the USB rate, within the bridge's cap.
pub fn bit_rate(width: u32, height: u32, fps: u32, codec: VideoCodec, route: Route) -> u32 {
    let pixels = f64::from(width.max(1)) * f64::from(height.max(1));
    let size = (pixels / REFERENCE_PIXELS).powf(0.8);
    let speed = (f64::from(fps.clamp(1, 240)) / REFERENCE_FPS).powf(0.6);
    let codec = match codec {
        VideoCodec::H264 => 1.0,
        VideoCodec::H265 => 0.65,
    };
    let (share, max) = match route {
        Route::Usb => (1.0, USB_MAX_BIT_RATE),
        Route::Bridge => (0.4, BRIDGE_MAX_BIT_RATE),
    };
    let rate = REFERENCE_RATE * size * speed * codec * share;
    round_rate(rate.clamp(f64::from(MIN_BIT_RATE), f64::from(max)))
}

fn round_rate(rate: f64) -> u32 {
    ((rate / 100_000.0).round() * 100_000.0) as u32
}

/// What the stream did since the previous sample (about one second).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkSample {
    /// Frames that arrived.
    pub received: u32,
    /// Frames thrown away because they came too late.
    pub dropped: u32,
    /// How far the picture is behind the phone, in ms.
    pub delay_ms: u32,
}

impl LinkSample {
    /// More than 1 frame in 20 lost, or a quarter of a second behind.
    pub fn is_congested(&self) -> bool {
        let all = u64::from(self.received) + u64::from(self.dropped);
        u64::from(self.dropped) * 20 > all || self.delay_ms > 250
    }
}

/// Lowers the bit rate after two congested samples in a row and raises it again in small steps
/// once the link has been clean for a while. A raise that brings the congestion back doubles that
/// while, so a link that cannot carry the target settles instead of swinging.
///
/// Changing the rate may restart the encoder (one key frame), which is why changes are at least
/// [`RateControl::SETTLE`] apart.
#[derive(Clone, Debug)]
pub struct RateControl {
    target: u32,
    current: u32,
    congested: u32,
    clean: Duration,
    patience: Duration,
    changed: Option<(Instant, bool)>,
    last: Option<Instant>,
}

impl RateControl {
    /// Time a change gets to show its effect.
    pub const SETTLE: Duration = Duration::from_secs(4);
    /// Clean streaming before the first raise.
    pub const PATIENCE: Duration = Duration::from_secs(15);
    pub const MAX_PATIENCE: Duration = Duration::from_secs(240);

    pub fn new(target: u32) -> RateControl {
        RateControl {
            target,
            current: target,
            congested: 0,
            clean: Duration::ZERO,
            patience: Self::PATIENCE,
            changed: None,
            last: None,
        }
    }

    /// The rate to use now.
    pub fn current(&self) -> u32 {
        self.current
    }

    /// The display or the route changed: another target, keeping what the link was seen to carry.
    /// Returns the rate to use now.
    pub fn retarget(&mut self, target: u32) -> u32 {
        let share = f64::from(self.current) / f64::from(self.target.max(1));
        self.target = target;
        self.current = round_rate(f64::from(target) * share).clamp(self.floor(), target);
        self.current
    }

    /// A fifth of the target, never below 1 Mbit/s.
    fn floor(&self) -> u32 {
        (self.target / 5).max(1_000_000).min(self.target)
    }

    /// Takes one sample; `Some(rate)` when the rate should change. A still desktop sends no
    /// frames: such samples say nothing about the link and count neither way.
    pub fn observe(&mut self, sample: LinkSample, now: Instant) -> Option<u32> {
        let passed = self
            .last
            .replace(now)
            .map_or(Duration::ZERO, |l| now.saturating_duration_since(l))
            .min(Duration::from_secs(2));
        if self
            .changed
            .is_some_and(|(at, _)| now.saturating_duration_since(at) < Self::SETTLE)
        {
            return None;
        }
        if sample.received == 0 && sample.dropped == 0 {
            return None;
        }
        if sample.is_congested() {
            self.clean = Duration::ZERO;
            self.congested += 1;
            if self.congested < 2 {
                return None;
            }
            self.congested = 0;
            if let Some((at, true)) = self.changed {
                if now.saturating_duration_since(at) < self.patience * 2 {
                    self.patience = (self.patience * 2).min(Self::MAX_PATIENCE);
                }
            }
            return self.change(f64::from(self.current) * 0.7, now, false);
        }
        self.congested = 0;
        self.clean += passed;
        if self.current == self.target {
            if self.clean >= Self::MAX_PATIENCE {
                self.patience = Self::PATIENCE;
            }
            return None;
        }
        if self.clean < self.patience {
            return None;
        }
        self.clean = Duration::ZERO;
        self.change(f64::from(self.current) * 1.2, now, true)
    }

    fn change(&mut self, rate: f64, now: Instant, raised: bool) -> Option<u32> {
        let next = round_rate(rate).clamp(self.floor(), self.target);
        if next == self.current {
            return None;
        }
        self.current = next;
        self.changed = Some((now, raised));
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: LinkSample = LinkSample {
        received: 60,
        dropped: 1,
        delay_ms: 30,
    };
    const BAD: LinkSample = LinkSample {
        received: 40,
        dropped: 20,
        delay_ms: 30,
    };

    fn usb(w: u32, h: u32, fps: u32) -> u32 {
        bit_rate(w, h, fps, VideoCodec::H264, Route::Usb)
    }

    #[test]
    fn the_rate_follows_pixels_frames_codec_and_route() {
        assert_eq!(usb(1920, 1080, 60), 16_000_000);
        assert!(usb(1280, 720, 60) < 10_000_000);
        assert!((24_000_000..27_000_000).contains(&usb(2560, 1440, 60)));
        assert!((45_000_000..=USB_MAX_BIT_RATE).contains(&usb(3840, 2160, 60)));
        assert!(usb(1920, 1080, 30) < usb(1920, 1080, 60));
        assert!(usb(1920, 1080, 120) > usb(1920, 1080, 60));
        assert_eq!(usb(7680, 4320, 120), USB_MAX_BIT_RATE);
        assert_eq!(usb(0, 0, 0), MIN_BIT_RATE);
        let h265 = bit_rate(1920, 1080, 60, VideoCodec::H265, Route::Usb);
        assert_eq!(h265, 10_400_000);
        let wifi = |w, h| bit_rate(w, h, 60, VideoCodec::H264, Route::Bridge);
        assert_eq!(wifi(1920, 1080), 6_400_000);
        assert_eq!(wifi(3840, 2160), BRIDGE_MAX_BIT_RATE);
        for w in (320..=7680).step_by(160) {
            assert!(usb(w + 160, 1080, 60) >= usb(w, 1080, 60));
        }
    }

    #[test]
    fn congestion_steps_down_to_a_floor_and_a_spike_does_not() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut c = RateControl::new(16_000_000);
        assert_eq!(c.observe(BAD, at(0)), None);
        assert_eq!(c.observe(GOOD, at(1)), None);
        assert_eq!(c.observe(BAD, at(2)), None, "one bad second is a spike");
        assert_eq!(c.observe(BAD, at(3)), Some(11_200_000));
        // The change gets time to work.
        assert_eq!(c.observe(BAD, at(4)), None);
        assert_eq!(c.observe(BAD, at(5)), None);
        let mut lowest = c.current();
        for s in 7..120 {
            if let Some(r) = c.observe(BAD, at(s)) {
                assert!(r < lowest);
                lowest = r;
            }
        }
        assert_eq!(c.current(), 3_200_000);
        let slow = LinkSample {
            delay_ms: 400,
            ..GOOD
        };
        assert!(slow.is_congested() && !GOOD.is_congested());
    }

    #[test]
    fn a_clean_link_climbs_back_and_a_still_desktop_proves_nothing() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut c = RateControl::new(16_000_000);
        c.observe(BAD, at(0));
        assert_eq!(c.observe(BAD, at(1)), Some(11_200_000));
        for s in 6..60 {
            assert_eq!(c.observe(LinkSample::default(), at(s)), None);
        }
        let mut raises = Vec::new();
        for s in 60..200 {
            raises.extend(c.observe(GOOD, at(s)).map(|r| (s, r)));
        }
        assert_eq!(raises.first().map(|r| r.1), Some(13_400_000));
        assert!(
            raises[0].0 >= 74,
            "after {:?} of traffic",
            RateControl::PATIENCE
        );
        assert_eq!(c.current(), 16_000_000);
    }

    #[test]
    fn a_link_that_cannot_carry_more_is_probed_less_often() {
        // Congested above 12 Mbit/s, clean below.
        let t0 = Instant::now();
        let mut c = RateControl::new(16_000_000);
        let mut raises = Vec::new();
        for s in 0..1500u64 {
            let now = t0 + Duration::from_secs(s);
            let sample = if c.current() > 12_000_000 { BAD } else { GOOD };
            let before = c.current();
            if c.observe(sample, now)
                .is_some_and(|r| r > before && r > 12_000_000)
            {
                raises.push(s);
            }
        }
        assert!(raises.len() < 12, "{raises:?}");
        let gaps: Vec<u64> = raises.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.last() > gaps.first(), "{gaps:?}");
    }

    #[test]
    fn another_size_keeps_what_the_link_was_seen_to_carry() {
        let t0 = Instant::now();
        let mut c = RateControl::new(16_000_000);
        c.observe(BAD, t0);
        c.observe(BAD, t0 + Duration::from_secs(1));
        assert_eq!(c.retarget(8_000_000), 5_600_000);
        assert_eq!(c.current(), 5_600_000);
    }
}
