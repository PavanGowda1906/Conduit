//! Wi-Fi Only with no LAN endpoints must keep retrying (not kill the manager), and dial as soon
//! as an endpoint is supplied.

use conduit_transport::{ConnectionState, LanEndpoint, NoopHooks, TransportConfig, TransportHandle, TransportMode};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

#[tokio::test]
async fn wifi_only_without_endpoints_retries_then_dials_new_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let mut cfg = TransportConfig::new(port, vec![7; 32]);
    cfg.mode = TransportMode::WifiOnly;
    let h = TransportHandle::spawn(cfg, Arc::new(NoopHooks));
    let mut st = h.subscribe_session();
    h.connect();
    tokio::time::timeout(Duration::from_secs(3), async {
        while st.borrow_and_update().state != ConnectionState::Reconnecting {
            st.changed().await.expect("manager alive");
        }
    })
    .await
    .expect("reconnecting");
    assert_eq!(h.last_error(), Some(conduit_transport::TransportError::Io(std::io::ErrorKind::AddrNotAvailable)));

    h.set_lan_endpoints(vec![LanEndpoint { host: IpAddr::V4(Ipv4Addr::LOCALHOST), port }]).expect("endpoints");
    let accepted = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await;
    assert!(matches!(accepted, Ok(Ok(_))), "dialed the new endpoint");
    h.disconnect();
}
