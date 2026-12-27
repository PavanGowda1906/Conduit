//! Asks the phone over Bluetooth where it is when the network doesn't say ([`conduit_platform::bluetooth`]): only
//! while the active phone is wanted and has been away for a few seconds, never on USB Only, and not when it was
//! reached but refused. Also finds the phone for a pairing code it can't answer over the network.

use crate::state::StateData;
use crate::ui::Ctx;
use conduit_ffi::{ConnState, ConnectionProblem, PairingSessionHandle, TransportMode};
use conduit_platform::bluetooth::{find, Finder, Pace};
use conduit_platform::lan::{self, EndpointCandidate};
use conduit_protocol::ble::BleKeys;
use conduit_protocol::PairingUri;
use gtk::glib;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(2);
/// The network gets this long first.
const DELAY: Duration = Duration::from_secs(6);
/// How long the phone's word about its addresses counts.
const FRESH: Duration = Duration::from_secs(600);

/// What the phone said, and where this computer was then: on another network it means nothing.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Answer {
    pub endpoints: Vec<EndpointCandidate>,
    pub gateway: Option<String>,
}

struct Search {
    peer: String,
    _finder: Finder,
}

#[derive(Default)]
struct State {
    away_since: Option<Instant>,
    search: Option<Search>,
    answer: Option<(String, Answer, Instant)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

pub fn start(ctx: &Ctx) {
    let c = ctx.clone();
    glib::timeout_add_local(TICK, move || {
        tick(&c);
        glib::ControlFlow::Continue
    });
}

fn tick(ctx: &Ctx) {
    let (trying, peer) = ctx.state.with(|d| (is_trying(d), d.paired_summary().map(|p| p.peer_id.clone())));
    let peer = peer.filter(|_| trying);
    let ready = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.away_since = peer.as_ref().map(|_| s.away_since.unwrap_or_else(Instant::now));
        let long_enough = s.away_since.is_some_and(|t| t.elapsed() >= DELAY);
        // Connected, not wanted any more, or another phone: the search ends with its finder.
        if !long_enough || s.search.as_ref().map(|x| &x.peer) != peer.as_ref() {
            s.search = None;
        }
        long_enough && s.search.is_none()
    });
    if let (true, Some(peer)) = (ready, peer) {
        // Without the key (the keyring is locked) the next tick asks again.
        if let Some(keys) = crate::session::phone_link(&peer) {
            search(ctx, peer, keys);
        }
    }
}

/// The phone is wanted and can't be reached. After the user's own Disconnect, or when the phone itself refused, an
/// address can't help, and every question wakes its radio.
fn is_trying(d: &StateData) -> bool {
    !matches!(d.session.state, ConnState::Active | ConnState::Disconnected)
        && d.transport_mode != TransportMode::UsbOnly
        && !matches!(d.session.problem, Some(ConnectionProblem::PausedOnPhone | ConnectionProblem::AuthRejected))
}

fn search(ctx: &Ctx, peer: String, keys: Arc<BleKeys>) {
    let (finder, mut answers) = find(&ctx.hub.runtime(), keys, Pace::PAIRED);
    STATE.with(|s| s.borrow_mut().search = Some(Search { peer: peer.clone(), _finder: finder }));
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        while let Some(endpoints) = answers.recv().await {
            let gateway = ctx.hub.run(async { tokio::task::spawn_blocking(lan::default_gateway).await.ok() }).await;
            let gateway = gateway.flatten().flatten().map(|g| g.to_string());
            let answer = (peer.clone(), Answer { endpoints, gateway }, Instant::now());
            STATE.with(|s| s.borrow_mut().answer = Some(answer));
            crate::session::recompute_endpoints(&ctx);
        }
    });
}

/// What `peer` last said about itself, while that still counts.
pub fn answer(peer: &str) -> Answer {
    STATE.with(|s| match &s.borrow().answer {
        Some((p, answer, at)) if p == peer && at.elapsed() < FRESH => answer.clone(),
        _ => Answer::default(),
    })
}

/// While the pairing code `uri` is shown: a phone that can't reach this computer (behind a router) listens instead
/// and says where; it is dialled into the same pairing. Ends when the returned value is dropped.
pub fn find_for_pairing(ctx: &Ctx, uri: &str, pairing: Arc<PairingSessionHandle>) -> Option<Finder> {
    let keys = Arc::new(BleKeys::derive_for_pairing(&PairingUri::parse(uri).ok()?.token).ok()?);
    let (finder, mut answers) = find(&ctx.hub.runtime(), keys, Pace::PAIRING);
    let hub = ctx.hub.clone();
    glib::spawn_future_local(async move {
        while let Some(endpoints) = answers.recv().await {
            for at in endpoints {
                let p = Arc::clone(&pairing);
                hub.spawn(async move { p.dial_phone(at.host, at.port).await }, |_| {});
            }
        }
    });
    Some(finder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_when_an_address_can_help() {
        let mut d = StateData::default();
        assert!(!is_trying(&d), "the user disconnected");
        d.session.state = ConnState::Reconnecting;
        assert!(is_trying(&d));
        for refused in [ConnectionProblem::PausedOnPhone, ConnectionProblem::AuthRejected] {
            d.session.problem = Some(refused);
            assert!(!is_trying(&d));
        }
        d.session.problem = Some(ConnectionProblem::PhoneUnreachable);
        assert!(is_trying(&d));
        d.transport_mode = TransportMode::UsbOnly;
        assert!(!is_trying(&d));
        d.transport_mode = TransportMode::Auto;
        d.session.state = ConnState::Active;
        assert!(!is_trying(&d));
    }
}
