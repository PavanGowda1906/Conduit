use conduit_protocol::is_allowed_lan_ip;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use crate::usb_gate::UsbPolicy;
use crate::usb_watch::UsbPresence;
use std::time::Duration;
use tokio::sync::watch;
use zeroize::Zeroizing;

/// The long-lived pairing secret: wiped from memory when the last copy is dropped (F-21).
pub type SessionSecret = Zeroizing<Vec<u8>>;

/// Candidate peer-to-peer LAN endpoint (`ip:port`) verified against the private/link-local allowlist.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LanEndpoint {
    pub host: IpAddr,
    pub port: u16,
}

impl LanEndpoint {
    /// Creates a new LAN endpoint after verifying `host` is a loopback, RFC 1918 private,
    /// IPv4 link-local, or IPv6 ULA/link-local address and `port != 0`.
    pub fn new(host: IpAddr, port: u16) -> Result<Self, &'static str> {
        if port == 0 {
            return Err("LAN port must be non-zero");
        }
        if !is_allowed_lan_ip(host) {
            return Err("LAN host IP must be loopback, private, or link-local");
        }
        Ok(Self { host, port })
    }

    pub fn socket_addr(&self) -> SocketAddr {
        SocketAddr::new(self.host, self.port)
    }
}

/// User-selectable tunnel route policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportMode {
    /// Prefer USB loopback (`127.0.0.1`) first and fall back to encrypted LAN TCP when unavailable.
    #[default]
    Auto,
    /// Require USB (`adb forward` loopback) only.
    UsbOnly,
    /// Require peer-to-peer encrypted LAN TCP without touching ADB hooks.
    WifiOnly,
}

/// Active transport route currently carrying the encrypted Protocol v3 tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportRoute {
    UsbLoopback,
    LanTcp { host: IpAddr, port: u16 },
}

#[derive(Clone)]
pub struct TransportConfig {
    /// Loopback port (the host side of `adb forward`).
    pub port: u16,
    /// Pre-shared session secret used for challenge-response auth. Zeroized on drop.
    pub secret: SessionSecret,
    pub ping_interval: Duration,
    pub ping_timeout: Duration,
    pub connect_timeout: Duration,
    /// Connect timeout per encrypted LAN candidate endpoint.
    pub lan_connect_timeout: Duration,
    pub handshake_timeout: Duration,
    pub hook_timeout: Duration,
    pub backoff_min: Duration,
    pub backoff_max: Duration,
    /// Wait between tries while the phone's user paused connections. The phone ends such a pause
    /// by itself, so this keeps asking, but gently.
    pub paused_retry: Duration,
    pub mode: TransportMode,
    pub lan_endpoints: Vec<LanEndpoint>,
    /// Debounced USB presence of the paired phone (see `usb_watch`). `None`: presence is
    /// unknown and the manager simply tries USB first in Auto, as without a watcher.
    pub usb_presence: Option<watch::Receiver<UsbPresence>>,
    /// Which USB serials belong to this phone and which to others (hosts with several phones).
    pub usb_policy: UsbPolicy,
    /// The adb hooks address one known serial (never a lookup).
    pub usb_pinned: bool,
    /// Receives the presence adb features outside the tunnel may use: never another phone.
    pub usb_feature_presence: Option<watch::Sender<UsbPresence>>,
    /// Auto mode on Wi-Fi: wait between failed or deferred USB upgrade attempts (doubles to max).
    pub upgrade_retry_min: Duration,
    pub upgrade_retry_max: Duration,
    /// Longest wait for in-flight calls to finish before an upgrade commits; longer means
    /// "busy". Must stay under the phone's 3 s pre-auth read timeout.
    pub quiesce_timeout: Duration,
    /// After the USB session is up, how long to keep reading the old Wi-Fi socket until the
    /// phone closes it (it delivers pushes that were already on the way).
    pub drain_timeout: Duration,
    /// A media frame within this window means a stream is live: never upgrade under it.
    pub media_busy_window: Duration,
    /// Default deadline of every `TransportHandle::call` / `ping` (R-11). Covers queueing
    /// behind bulk frames as well as the phone's work, so it is generous; a single phone RPC
    /// worker stuck on one request can no longer hang callers (and the feeds) forever.
    pub rpc_timeout: Duration,
    /// How long a LAN address that rejected this key is left alone, doubling with every further
    /// refusal up to `refused_lan_wait_max`.
    pub refused_lan_wait_min: Duration,
    pub refused_lan_wait_max: Duration,
}

/// Default [`TransportConfig::rpc_timeout`].
pub const DEFAULT_RPC_TIMEOUT: Duration = Duration::from_secs(30);

impl TransportConfig {
    /// `secret` is taken over (a plain `Vec<u8>` converts) and wiped when the config goes.
    pub fn new(port: u16, secret: impl Into<SessionSecret>) -> Self {
        Self {
            port,
            secret: secret.into(),
            ping_interval: Duration::from_secs(5),
            ping_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(3),
            lan_connect_timeout: Duration::from_secs(2),
            handshake_timeout: Duration::from_secs(5),
            hook_timeout: Duration::from_secs(15),
            backoff_min: Duration::from_millis(250),
            backoff_max: Duration::from_secs(5),
            paused_retry: Duration::from_secs(15),
            mode: TransportMode::Auto,
            lan_endpoints: Vec::new(),
            usb_presence: None,
            usb_policy: UsbPolicy::default(),
            usb_pinned: false,
            usb_feature_presence: None,
            upgrade_retry_min: Duration::from_secs(5),
            upgrade_retry_max: Duration::from_secs(60),
            quiesce_timeout: Duration::from_secs(2),
            drain_timeout: Duration::from_secs(1),
            media_busy_window: Duration::from_secs(2),
            rpc_timeout: DEFAULT_RPC_TIMEOUT,
            refused_lan_wait_min: Duration::from_secs(30),
            refused_lan_wait_max: Duration::from_secs(15 * 60),
        }
    }

    /// USB ADB-forwarded loopback socket address (`127.0.0.1:port`).
    pub fn addr(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port))
    }
}

impl fmt::Debug for TransportConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportConfig")
            .field("port", &self.port)
            .field("mode", &self.mode)
            .field("lan_endpoints", &self.lan_endpoints)
            .field("secret", &"<redacted>")
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_wiping(_: &SessionSecret) {}

    /// F-21: the secret is held as a wiping buffer (type-checked here), a plain `Vec` still
    /// converts, and `Debug` never shows it.
    #[test]
    fn secret_is_a_zeroizing_buffer_and_redacted() {
        let cfg = TransportConfig::new(27777, vec![0x5A; 32]);
        is_wiping(&cfg.secret);
        assert_eq!(cfg.secret.as_slice(), &[0x5A; 32]);
        let copy = cfg.clone();
        is_wiping(&copy.secret);
        let bridge = crate::bridge::BridgeConfig::new(SessionSecret::clone(&cfg.secret), copy.addr());
        is_wiping(&bridge.secret);
        let dbg = format!("{cfg:?}");
        assert!(dbg.contains("<redacted>") && !dbg.contains("90"), "{dbg}");
    }
}
