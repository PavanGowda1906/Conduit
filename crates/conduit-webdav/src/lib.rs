//! Embedded WebDAV Class 2 server (RFC 4918) that exposes the phone's storage to Finder.
//!
//! Binds only to `127.0.0.1` on an ephemeral port. macOS Finder metadata (`.DS_Store`, `._*`,
//! `.Spotlight-V100`, ...) is absorbed in a capped in-memory store and never reaches the phone.
//! Requests carrying an `Origin` header or a non-loopback `Host` are rejected, and every request
//! needs HTTP Basic credentials (user `conduit`, a random per-start token as password).

mod auth;
mod dav;
mod encode;
mod http;
mod junk;
mod locks;
mod server;
mod stall;

use std::net::{IpAddr, Ipv4Addr};

pub use auth::USERNAME;
pub use junk::DEFAULT_CAP as META_STORE_CAP;
pub use server::{sanitize_volume_name, WebDavServer};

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
