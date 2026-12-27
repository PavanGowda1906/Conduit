//! "Find Phone Behind a Router": for a phone that tethers this computer's router. Every 15 seconds while the phone is
//! away it asks who sits behind the router ([`conduit_platform::upstream`]) and adds those addresses to the end of the
//! dial list. Off until the user turns it on; never on the phone's own hotspot, where the next hop is the carrier.

use crate::state::{Changes, StateData};
use crate::ui::Ctx;
use conduit_ffi::ActiveRoute;
use conduit_platform::{lan, upstream};
use gtk::glib;
use std::cell::RefCell;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(15);
const TIMEOUT: Duration = Duration::from_secs(1);

#[derive(Default)]
struct Search {
    hops: upstream::HopTracker,
    timer: Option<glib::SourceId>,
    asking: bool,
    /// This system does not let an app send an echo.
    refused: bool,
    active: bool,
}

thread_local! {
    static SEARCH: RefCell<Search> = RefCell::default();
}

/// Follows the switch and the connection from now on.
pub fn start(ctx: &Ctx) {
    let c = ctx.clone();
    ctx.state.listen(move |d, ch| {
        if ch.contains(Changes::SETTINGS) {
            follow_switch(&c);
        }
        let active = d.is_active();
        if SEARCH.with(|s| std::mem::replace(&mut s.borrow_mut().active, active)) && !active {
            // The phone may have tethered again with a new address: look right away.
            sweep(&c);
        }
    });
}

fn follow_switch(ctx: &Ctx) {
    let on = ctx.settings.borrow().find_phone_behind_router;
    if on == SEARCH.with(|s| s.borrow().timer.is_some()) {
        return;
    }
    if on {
        let c = ctx.clone();
        let timer = glib::timeout_add_local(EVERY, move || {
            if !SEARCH.with(|s| s.borrow().active) {
                sweep(&c);
            }
            glib::ControlFlow::Continue
        });
        SEARCH.with(|s| s.borrow_mut().timer = Some(timer));
        sweep(ctx);
    } else {
        let was = SEARCH.with(|s| std::mem::take(&mut *s.borrow_mut()));
        SEARCH.with(|s| s.borrow_mut().active = was.active);
        if let Some(timer) = was.timer {
            timer.remove();
        }
        changed(ctx);
    }
}

/// One look behind the router, off the main thread.
pub fn sweep(ctx: &Ctx) {
    let wanted = SEARCH.with(|s| s.borrow().timer.is_some() && !s.borrow().asking);
    if !wanted || !ctx.state.with(StateData::is_paired) {
        return;
    }
    let own = ctx.state.with(phone_hosts);
    let ttls = SEARCH.with(|s| {
        let mut s = s.borrow_mut();
        s.asking = true;
        s.hops.next_ttls()
    });
    let c = ctx.clone();
    ctx.hub.spawn_blocking(
        move || {
            let gateway = lan::default_gateway().map(|g| g.to_string());
            let hotspot = lan::desktop_is_on_phone_hotspot(gateway.as_deref(), &own, None, None);
            ((!hotspot).then(|| upstream::sweep(ttls, TIMEOUT)), gateway)
        },
        move |(answers, gateway)| {
            let new = SEARCH.with(|s| {
                let mut s = s.borrow_mut();
                s.asking = false;
                if s.timer.is_none() {
                    return false; // switched off meanwhile
                }
                let was_refused = s.refused;
                s.refused = matches!(answers, Some(Err(_)));
                let found = match answers {
                    Some(Ok(a)) => s.hops.record(a, gateway.as_deref()),
                    _ => s.hops.gateway_is(gateway.as_deref()),
                };
                found || s.refused != was_refused
            });
            if new {
                changed(&c);
            }
        },
    );
}

/// Where the phone itself was: its own list, the session's address, and the last one that worked.
fn phone_hosts(d: &StateData) -> Vec<String> {
    let own = d.phone_lan.iter().flat_map(|l| l.hosts.iter().cloned());
    own.chain(route_host(d)).chain(d.paired_summary().and_then(|p| p.last_lan_host.clone())).collect()
}

fn route_host(d: &StateData) -> Option<String> {
    match &d.session.route {
        ActiveRoute::Wifi { host, .. } => Some(host.clone()),
        _ => None,
    }
}

fn changed(ctx: &Ctx) {
    crate::session::recompute_endpoints(ctx);
    ctx.state.touch(Changes::SESSION);
}

/// The hops to dial for `peer`, nearest first.
pub fn hops(ctx: &Ctx, peer: &str, others: bool) -> Vec<String> {
    let found = SEARCH.with(|s| s.borrow().hops.dial_hops());
    if found.is_empty() {
        return found;
    }
    let own = ctx.state.with(phone_hosts);
    upstream::hops_for_phone(&found, peer, &own, ctx.settings.borrow().phone_behind_router.as_deref(), others)
}

/// The phone in use has `hosts`; `connected`: a session runs to the first one, so nothing past it is looked at.
pub fn phone_is_at(ctx: &Ctx, peer: &str, hosts: &[String], connected: bool) {
    let found = SEARCH.with(|s| s.borrow().hops.dial_hops());
    if !hosts.iter().any(|h| found.contains(h)) {
        return;
    }
    if ctx.settings.borrow().phone_behind_router.as_deref() != Some(peer) {
        ctx.update_settings(|s| s.phone_behind_router = Some(peer.to_owned()));
    }
    if connected && hosts.first().is_some_and(|h| SEARCH.with(|s| s.borrow_mut().hops.phone_connected(h))) {
        changed(ctx);
    }
}

/// The line under the switch.
pub fn status(ctx: &Ctx) -> String {
    let (on, refused, found) = SEARCH.with(|s| {
        let s = s.borrow();
        (s.timer.is_some(), s.refused, s.hops.dial_hops())
    });
    let at = ctx.state.with(|d| route_host(d).filter(|_| d.is_active()));
    status_line(on, refused, at.as_deref(), &found)
}

fn status_line(on: bool, refused: bool, at: Option<&str>, found: &[String]) -> String {
    if !on {
        return "For a phone that tethers your router (Ethernet or USB). Leave off on networks you don't own".into();
    }
    if let Some(host) = at.filter(|h| found.iter().any(|f| f == h)) {
        return format!("Phone found behind the router at {host}");
    }
    match found.len() {
        _ if refused => "This system doesn't let apps look behind the router (net.ipv4.ping_group_range)".into(),
        0 => "Looking behind this computer's router…".into(),
        1 => "Trying 1 address behind this computer's router…".into(),
        n => format!("Trying {n} addresses behind this computer's router…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_says_what_is_going_on() {
        let one = ["10.9.8.20".to_owned()];
        let two = ["10.9.8.20".to_owned(), "192.168.0.1".to_owned()];
        assert!(status_line(false, false, None, &one).starts_with("For a phone that tethers your router"));
        assert_eq!(status_line(true, false, None, &[]), "Looking behind this computer's router…");
        assert_eq!(status_line(true, false, None, &one), "Trying 1 address behind this computer's router…");
        assert_eq!(status_line(true, false, Some("192.168.0.7"), &two), "Trying 2 addresses behind this computer's router…");
        assert_eq!(status_line(true, false, Some("10.9.8.20"), &two), "Phone found behind the router at 10.9.8.20");
        assert!(status_line(true, true, None, &[]).contains("ping_group_range"));
    }
}
