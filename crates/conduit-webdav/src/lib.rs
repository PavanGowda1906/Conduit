//! Loopback WebDAV server. Scaffold only: mounting lands in a later slice.

use std::net::{IpAddr, Ipv4Addr};

/// The only address the WebDAV server may ever bind to.
pub const BIND_ADDR: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binds_loopback_only() {
        assert!(BIND_ADDR.is_loopback());
    }
}
