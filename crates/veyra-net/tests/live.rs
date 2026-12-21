//! Live-network test, gated on `VEYRA_LIVE_NET=1`.
//! Without the variable the test passes trivially and prints the
//! skip — the skip is never counted as a fetch.

#![cfg(feature = "network")]

use veyra_net::{HttpClient, HyperClient, NetConfig};

#[test]
fn live_example_com() {
    if std::env::var("VEYRA_LIVE_NET").as_deref() != Ok("1") {
        println!("live test skipped: set VEYRA_LIVE_NET=1 to fetch https://example.com");
        return;
    }
    let mut client = HyperClient::new(NetConfig::default()).unwrap();
    let resp = client.fetch("default", "https://example.com").unwrap();
    assert_eq!(resp.status, 200);
    assert!(resp.text_lossy().contains("Example Domain"));
}
