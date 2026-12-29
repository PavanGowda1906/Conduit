//! The phone starts and stops the mirror, PC Mode and the camera on this computer, and sees what
//! runs (wire format in `conduit_protocol::surfaces`). The phone only ever asks to be shown here, so
//! this needs no permission of its own, unlike Remote PC.

use crate::media::WirelessLens;
use crate::{ConduitClient, ConduitError, StateSubscription};
use conduit_protocol::rpc::{STATUS_NOT_FOUND, STATUS_OK};
use conduit_protocol::surfaces::{self as wire, LensRequest, SurfaceRequest, Surfaces, SurfacesState, METHOD_SURFACES_STATE};
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PhoneSurface {
    Mirror,
    PcMode,
    Camera,
}

impl From<wire::Surface> for PhoneSurface {
    fn from(s: wire::Surface) -> Self {
        match s {
            wire::Surface::Mirror => Self::Mirror,
            wire::Surface::PcMode => Self::PcMode,
            wire::Surface::Camera => Self::Camera,
        }
    }
}

impl From<PhoneSurface> for wire::Surface {
    fn from(s: PhoneSurface) -> Self {
        match s {
            PhoneSurface::Mirror => Self::Mirror,
            PhoneSurface::PcMode => Self::PcMode,
            PhoneSurface::Camera => Self::Camera,
        }
    }
}

/// What this computer could start now, what is open, and why something cannot start.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct PhoneSurfacesState {
    pub can: Vec<PhoneSurface>,
    pub running: Vec<PhoneSurface>,
    pub why: String,
    /// The running camera's lens; `None` when it cannot be switched now.
    pub lens: Option<WirelessLens>,
}

/// What the user of the phone asks this computer for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneRequest {
    /// `surface` open (`on`) or closed.
    Show { surface: PhoneSurface, on: bool },
    /// The running camera with this lens.
    Lens(WirelessLens),
}

impl PhoneRequest {
    fn from_push(push: &conduit_protocol::rpc::Push) -> Option<Self> {
        SurfaceRequest::from_push(push)
            .map(|r| Self::Show { surface: r.surface.into(), on: r.on })
            .or_else(|| LensRequest::from_push(push).map(|r| Self::Lens(r.0.into())))
    }
}

impl PhoneSurfacesState {
    fn to_wire(&self) -> SurfacesState {
        let set = |list: &[PhoneSurface]| list.iter().fold(Surfaces::default(), |all, s| all.with((*s).into(), true));
        let mut end = self.why.len().min(wire::MAX_WHY_LEN);
        while !self.why.is_char_boundary(end) {
            end -= 1;
        }
        SurfacesState { can: set(&self.can), running: set(&self.running), why: self.why[..end].to_owned(), lens: self.lens.map(Into::into) }
    }
}

/// Receives what the phone asks for, in order, on a background thread.
#[uniffi::export(with_foreign)]
pub trait PhoneSurfaceListener: Send + Sync {
    /// The user of the phone wants `surface` open (`on`) or closed.
    fn on_surface_request(&self, surface: PhoneSurface, on: bool);
    /// They want the running camera to show `lens`.
    fn on_lens_request(&self, lens: WirelessLens);
}

impl ConduitClient {
    /// Calls `on_request` for each request of the phone, across reconnects, until cancelled.
    pub fn subscribe_surface_requests(&self, on_request: impl Fn(PhoneRequest) + Send + Sync + 'static) -> Arc<StateSubscription> {
        let mut rx = self.handle().subscribe_push();
        let task = self.spawn_feed(async move {
            loop {
                match rx.recv().await {
                    Ok(push) => {
                        if let Some(request) = PhoneRequest::from_push(&push) {
                            on_request(request);
                        }
                    }
                    // A lost request is a tap without an effect: the user taps again.
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
        Arc::new(StateSubscription { task })
    }
}

#[uniffi::export]
impl ConduitClient {
    pub fn subscribe_phone_surfaces(&self, listener: Arc<dyn PhoneSurfaceListener>) -> Arc<StateSubscription> {
        self.subscribe_surface_requests(move |request| match request {
            PhoneRequest::Show { surface, on } => listener.on_surface_request(surface, on),
            PhoneRequest::Lens(lens) => listener.on_lens_request(lens),
        })
    }

    /// Tells the phone what could start and what runs here. False: its app is too old to be told.
    #[uniffi::method(async_runtime = "tokio")]
    pub async fn send_phone_surfaces(&self, state: PhoneSurfacesState) -> Result<bool, ConduitError> {
        let body = state
            .to_wire()
            .encode()
            .map_err(|_| ConduitError::InvalidArgument { reason: "malformed surfaces state".into() })?;
        match self.handle().call(METHOD_SURFACES_STATE, body).await?.status {
            STATUS_OK => Ok(true),
            STATUS_NOT_FOUND => Ok(false),
            status => Err(ConduitError::Remote { status }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_names_the_same_surfaces_on_the_wire() {
        let state = PhoneSurfacesState {
            can: vec![PhoneSurface::Mirror, PhoneSurface::Camera],
            running: vec![PhoneSurface::PcMode],
            why: "é".repeat(200),
            lens: Some(WirelessLens::Front),
        };
        let wire = state.to_wire();
        let (can, running): (Vec<bool>, Vec<bool>) =
            wire::Surface::ALL.iter().map(|s| (wire.can.has(*s), wire.running.has(*s))).unzip();
        assert_eq!(can, [true, false, true]);
        assert_eq!(running, [false, true, false]);
        assert_eq!(wire.why.len(), wire::MAX_WHY_LEN);
        assert!(wire.encode().is_ok());
        assert_eq!(wire.lens, Some(conduit_protocol::media::CameraLens::Front));
        let push = |topic: &str, body: Vec<u8>| conduit_protocol::rpc::Push { topic: topic.into(), body };
        assert_eq!(PhoneRequest::from_push(&push(wire::TOPIC_SURFACES_LENS, vec![2])), Some(PhoneRequest::Lens(WirelessLens::Front)));
        assert_eq!(PhoneRequest::from_push(&push(wire::TOPIC_SURFACES_REQUEST, vec![3, 0])),
                   Some(PhoneRequest::Show { surface: PhoneSurface::Camera, on: false }));
        assert_eq!(PhoneRequest::from_push(&push("clip.set", vec![1])), None);
        for s in wire::Surface::ALL {
            assert_eq!(wire::Surface::from(PhoneSurface::from(s)), s);
        }
    }
}
