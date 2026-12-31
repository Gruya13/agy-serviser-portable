//! Live integracioni testovi protiv realnog `ServiceHub` staging servera na radioničkom LAN-u.
//!
//! Svi testovi su označeni sa `#[ignore]` kako ne bi zavisili od LAN-a u GitHub Actions CI-ju.
//! Pokretanje uživo:
//! `cargo test -p serviser-core --test live_staging -- --ignored --nocapture`

use std::time::Duration;

use serviser_core::config::Channel;
use serviser_core::discovery::discover_hub_udp;
use serviser_core::error::CoreError;
use serviser_core::hardware::collect_hardware_fingerprint;
use serviser_core::health::check_health_fail_closed;
use serviser_core::pairing::PairingClient;
use serviser_core::protocol::{
    CLIENT_SYSTEM, ClientMode, HEADER_CLIENT_SYSTEM, HEADER_ENVIRONMENT, HEADER_PROTOCOL_VERSION,
    PROTOCOL_VERSION, PairingStatusResponse,
};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::header::{AUTHORIZATION, HeaderValue};

const STAGING_URL: &str = "http://192.168.170.254:8081";
const PROD_URL: &str = "http://192.168.170.254:8080";

#[tokio::test]
#[ignore = "Zahteva živ radionički LAN ServiceHub staging server (:8889 / :8081)"]
async fn live_udp_discovery_staging_8889() {
    let hint = "192.168.170.254".parse().ok();
    let found = discover_hub_udp(Channel::Staging, 8889, Duration::from_secs(2), hint)
        .await
        .expect("Očekivan UDP odgovor sa staging porta 8889");
    println!("UDP discovered staging URL: {found}");
    assert_eq!(found, STAGING_URL);
}

#[tokio::test]
#[ignore = "Zahteva živ radionički LAN ServiceHub staging server"]
async fn live_sec06_fail_closed_staging_and_mismatch() {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .build()
        .unwrap();

    // 1. Ispravan staging -> staging
    let health = check_health_fail_closed(&http, STAGING_URL, Channel::Staging)
        .await
        .expect("staging health mora proći");
    println!("Staging health OK: {health:?}");
    assert_eq!(health.environment, "staging");
    assert_eq!(health.protocol_version, PROTOCOL_VERSION);

    // 2. Fail-closed: production zaglavlje na staging serveru mora dati HTTP 409 / EnvironmentMismatch
    let err = check_health_fail_closed(&http, STAGING_URL, Channel::Production)
        .await
        .expect_err("production -> staging mora biti blokiran");
    println!("Production->staging blokiran: {err}");
    assert!(matches!(err, CoreError::EnvironmentMismatch { .. }));

    // 3. Staging zaglavlje na production serveru mora biti odbijeno (404/409/mismatch)
    let prod_err = check_health_fail_closed(&http, PROD_URL, Channel::Staging)
        .await
        .expect_err("staging -> production mora biti odbijen");
    println!("Staging->production odbijen: {prod_err}");
}

#[tokio::test]
#[ignore = "Zahteva živ radionički LAN ServiceHub staging server"]
async fn live_pairing_init_and_pending_status() {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let pairing = PairingClient::new(http, STAGING_URL, Channel::Staging);
    let fp = collect_hardware_fingerprint(&[]);

    let init = pairing
        .init_pairing(ClientMode::Cli, fp)
        .await
        .expect("POST /api/v2/pairing/init mora uspeti na staging-u");
    println!("Live pairing init OK: code={} poll_id={}", init.pairing_code, init.poll_id);
    assert!(init.pairing_code.starts_with("TK-"));
    assert!(!init.poll_id.is_empty());

    let status = pairing
        .poll_status(&init.poll_id)
        .await
        .expect("GET /api/v2/pairing/{poll_id}/status mora uspeti");
    println!("Live pairing status: {status:?}");
    assert!(matches!(status, PairingStatusResponse::Pending { .. }));
}

#[tokio::test]
#[ignore = "Zahteva živ radionički LAN ServiceHub staging server"]
async fn live_sec03_unauthorized_ws_rejected() {
    let url = "ws://192.168.170.254:8081/api/v2/sessions/ses_invalid/stream";
    let mut req = url.into_client_request().unwrap();
    let headers = req.headers_mut();
    headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer invalid_token"));
    headers.insert(HEADER_CLIENT_SYSTEM, HeaderValue::from_static(CLIENT_SYSTEM));
    headers.insert(HEADER_PROTOCOL_VERSION, HeaderValue::from_static(PROTOCOL_VERSION));
    headers.insert(HEADER_ENVIRONMENT, HeaderValue::from_static("staging"));

    let err = connect_async(req)
        .await
        .expect_err("WS sa nevažećim tokenom mora biti odbijen");
    println!("Unauthorized WS odbijen kako se očekuje: {err}");
}
