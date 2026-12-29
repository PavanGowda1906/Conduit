//! What the computer shows of the phone (mirror, PC Mode, phone camera), so the phone can say what
//! runs and start or stop it. All integers are little-endian.
//!
//! ```text
//! RPC  surfaces.state    computer -> phone   can u8 | running u8 | why str | lens u8   -> (empty; 404 on older phones)
//! PUSH surfaces.request  phone -> computer   surface u8 | on u8
//! PUSH surfaces.lens     phone -> computer   lens u8
//! ```
//!
//! `can` and `running` are bit sets: surface 1 (mirror) is bit 0, 2 (PC Mode) bit 1, 3 (camera) bit 2.
//! The computer sends its state when a session starts and whenever it changes. The phone asks for
//! nothing until it got one, so an older computer is never asked for what it does not know. A request
//! names the wanted state, never "the other one": sent twice it changes nothing.
//!
//! `lens` is the running camera's: 1 back, 2 front, 0 when it cannot be switched now (or, missing, by an older
//! computer). The phone offers the other one only while it is 1 or 2.

use crate::error::ProtocolError;
use crate::media::CameraLens;
use crate::rpc::Push;
use crate::wire::{put_string, Reader};

pub const METHOD_SURFACES_STATE: &str = "surfaces.state";
pub const TOPIC_SURFACES_REQUEST: &str = "surfaces.request";
pub const TOPIC_SURFACES_LENS: &str = "surfaces.lens";

/// Longest `why` in bytes.
pub const MAX_WHY_LEN: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Mirror,
    PcMode,
    Camera,
}

impl Surface {
    pub const ALL: [Surface; 3] = [Surface::Mirror, Surface::PcMode, Surface::Camera];

    fn code(self) -> u8 {
        match self {
            Self::Mirror => 1,
            Self::PcMode => 2,
            Self::Camera => 3,
        }
    }

    fn from_code(c: u8) -> Result<Self, ProtocolError> {
        Self::ALL.into_iter().find(|s| s.code() == c).ok_or(ProtocolError::Malformed("unknown surface"))
    }

    fn bit(self) -> u8 {
        1 << (self.code() - 1)
    }
}

/// A set of surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Surfaces(u8);

impl Surfaces {
    pub fn with(self, s: Surface, on: bool) -> Self {
        if on {
            Self(self.0 | s.bit())
        } else {
            self
        }
    }

    pub fn has(self, s: Surface) -> bool {
        self.0 & s.bit() != 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SurfacesState {
    /// What the computer could start now.
    pub can: Surfaces,
    /// What is open or opening.
    pub running: Surfaces,
    /// For the user: why something cannot start now (empty when everything can).
    pub why: String,
    /// The running camera's lens; `None` when it cannot be switched now.
    pub lens: Option<CameraLens>,
}

fn lens_code(lens: Option<CameraLens>) -> u8 {
    match lens {
        None => 0,
        Some(CameraLens::Back) => 1,
        Some(CameraLens::Front) => 2,
    }
}

fn lens_from_code(c: u8) -> Option<CameraLens> {
    match c {
        1 => Some(CameraLens::Back),
        2 => Some(CameraLens::Front),
        _ => None,
    }
}

impl SurfacesState {
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut out = vec![self.can.0, self.running.0];
        put_string(&mut out, &self.why, MAX_WHY_LEN)?;
        out.push(lens_code(self.lens));
        Ok(out)
    }

    /// Bits of surfaces this version does not know are kept and answer to nothing.
    pub fn decode(body: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(body);
        let (can, running) = (Surfaces(r.u8()?), Surfaces(r.u8()?));
        let why = r.string(MAX_WHY_LEN)?;
        let lens = if r.rest_len() > 0 { lens_from_code(r.u8()?) } else { None };
        let state = Self { can, running, why, lens };
        r.finish_lenient();
        Ok(state)
    }
}

/// The user of the phone wants `surface` open (`on`) or closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceRequest {
    pub surface: Surface,
    pub on: bool,
}

impl SurfaceRequest {
    pub fn encode(&self) -> Vec<u8> {
        vec![self.surface.code(), u8::from(self.on)]
    }

    pub fn decode(body: &[u8]) -> Result<Self, ProtocolError> {
        let mut r = Reader::new(body);
        let req = Self { surface: Surface::from_code(r.u8()?)?, on: r.bool()? };
        r.finish_lenient();
        Ok(req)
    }

    /// `None` for other topics and for malformed bodies.
    pub fn from_push(push: &Push) -> Option<Self> {
        if push.topic != TOPIC_SURFACES_REQUEST {
            return None;
        }
        Self::decode(&push.body).ok()
    }
}

/// The user of the phone wants the running camera to show this lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LensRequest(pub CameraLens);

impl LensRequest {
    pub fn encode(&self) -> Vec<u8> {
        vec![lens_code(Some(self.0))]
    }

    /// `None` for other topics and for malformed bodies.
    pub fn from_push(push: &Push) -> Option<Self> {
        if push.topic != TOPIC_SURFACES_LENS {
            return None;
        }
        push.body.first().and_then(|c| lens_from_code(*c)).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The same bytes are in the phone's SurfacesTest.kt.
    #[test]
    fn golden_bytes() {
        let state = SurfacesState {
            can: Surfaces::default().with(Surface::Mirror, true).with(Surface::Camera, true),
            running: Surfaces::default().with(Surface::Mirror, true).with(Surface::PcMode, false),
            why: "é".into(),
            lens: Some(CameraLens::Front),
        };
        assert_eq!(state.encode().unwrap(), [0b101, 0b001, 2, 0, 0xC3, 0xA9, 2]);
        assert_eq!(LensRequest(CameraLens::Back).encode(), [1]);
        assert_eq!(SurfaceRequest { surface: Surface::PcMode, on: true }.encode(), [2, 1]);
        assert_eq!(SurfaceRequest { surface: Surface::Camera, on: false }.encode(), [3, 0]);
    }

    #[test]
    fn state_roundtrip_and_a_newer_peer() {
        let state = SurfacesState { can: Surfaces::default().with(Surface::PcMode, true), ..Default::default() };
        let mut body = state.encode().unwrap();
        assert_eq!(SurfacesState::decode(&body).unwrap(), state);
        body[0] |= 0b1000_0000;
        body.push(9);
        let newer = SurfacesState::decode(&body).unwrap();
        assert_eq!(newer.lens, None);
        assert!(newer.can.has(Surface::PcMode) && !newer.can.has(Surface::Mirror));
        assert!(SurfacesState::decode(&body[..3]).is_err());
        assert!(SurfacesState { why: "x".repeat(MAX_WHY_LEN + 1), ..Default::default() }.encode().is_err());
    }

    #[test]
    fn the_lens_is_known_only_when_it_was_said() {
        for lens in [None, Some(CameraLens::Back), Some(CameraLens::Front)] {
            let state = SurfacesState { lens, ..Default::default() };
            let mut body = state.encode().unwrap();
            assert_eq!(SurfacesState::decode(&body).unwrap(), state);
            body.pop(); // a computer from before
            assert_eq!(SurfacesState::decode(&body).unwrap().lens, None);
            body.push(7);
            assert_eq!(SurfacesState::decode(&body).unwrap().lens, None);
        }
        let push = |topic: &str, body: &[u8]| Push { topic: topic.into(), body: body.to_vec() };
        for lens in [CameraLens::Back, CameraLens::Front] {
            let body = LensRequest(lens).encode();
            assert_eq!(LensRequest::from_push(&push(TOPIC_SURFACES_LENS, &body)), Some(LensRequest(lens)));
            assert_eq!(LensRequest::from_push(&push(TOPIC_SURFACES_REQUEST, &body)), None);
        }
        for bad in [&[][..], &[0], &[3]] {
            assert_eq!(LensRequest::from_push(&push(TOPIC_SURFACES_LENS, bad)), None, "{bad:?}");
        }
    }

    #[test]
    fn requests_are_checked() {
        for surface in Surface::ALL {
            for on in [true, false] {
                let req = SurfaceRequest { surface, on };
                let push = Push { topic: TOPIC_SURFACES_REQUEST.into(), body: req.encode() };
                assert_eq!(SurfaceRequest::from_push(&push), Some(req));
                assert_eq!(SurfaceRequest::from_push(&Push { topic: "remotepc.control".into(), body: req.encode() }), None);
            }
        }
        for bad in [&[][..], &[1], &[0, 1], &[4, 1], &[1, 2]] {
            assert!(SurfaceRequest::decode(bad).is_err(), "{bad:?}");
        }
    }
}
