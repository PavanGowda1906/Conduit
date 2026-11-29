use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

#[derive(Clone)]
pub struct TransportConfig {
    /// Loopback port (the host side of `adb forward`).
    pub port: u16,
    /// Pre-shared session secret used for challenge-response auth.
    pub secret: Vec<u8>,
    pub ping_interval: Duration,
    pub ping_timeout: Duration,
    pub connect_timeout: Duration,
    pub handshake_timeout: Duration,
    pub hook_timeout: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
}

impl TransportConfig {
    pub fn new(port: u16, secret: Vec<u8>) -> Self {
        Self {
            port,
            secret,
            ping_interval: Duration::from_secs(5),
            ping_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(3),
            handshake_timeout: Duration::from_secs(5),
            hook_timeout: Duration::from_secs(15),
            backoff_min: Duration::from_millis(250),
            backoff_max: Duration::from_secs(5),
        }
    }

    /// Always loopback; there is deliberately no way to configure another host.
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port))
    }
}

impl fmt::Debug for TransportConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportConfig")
            .field("port", &self.port)
            .field("secret", &"<redacted>")
            .finish_non_exhaustive()
    }
}
