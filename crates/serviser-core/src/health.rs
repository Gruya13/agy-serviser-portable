use http::HeaderMap;
use http::header::HeaderValue;
use reqwest::Client;

use crate::config::Channel;
use crate::error::{CoreError, Result};
use crate::protocol::{
    CLIENT_SYSTEM, HEADER_CLIENT_SYSTEM, HEADER_ENVIRONMENT, HEADER_PROTOCOL_VERSION,
    HealthResponse, PROTOCOL_VERSION,
};

/// Kreira obavezna `PROTOCOL_V2` HTTP zaglavlja.
pub fn build_v2_headers(channel: Channel) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(HEADER_CLIENT_SYSTEM, HeaderValue::from_static(CLIENT_SYSTEM));
    headers.insert(
        HEADER_PROTOCOL_VERSION,
        HeaderValue::from_static(PROTOCOL_VERSION),
    );
    headers.insert(
        HEADER_ENVIRONMENT,
        HeaderValue::from_static(channel.as_str()),
    );
    headers
}

/// Fail-closed provera `GET /api/v2/health` i usklađenosti okruženja (`SEC-06`).
pub async fn check_health_fail_closed(
    http_client: &Client,
    hub_url: &str,
    expected_channel: Channel,
) -> Result<HealthResponse> {
    let url = format!("{}/api/v2/health", hub_url.trim_end_matches('/'));
    let resp = http_client
        .get(&url)
        .headers(build_v2_headers(expected_channel))
        .send()
        .await
        .map_err(|e| CoreError::Unreachable(format!("{url}: {e}")))?;

    let status = resp.status().as_u16();
    if status == 409 {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::EnvironmentMismatch {
            expected: expected_channel.as_str().to_string(),
            actual: "mismatch".to_string(),
            reason: if body.is_empty() {
                "Server je odbio zahtev zbog neslaganja okruženja (HTTP 409 Conflict).".to_string()
            } else {
                body
            },
        });
    }
    if status == 401 || status == 403 {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::Unauthorized {
            status,
            reason: if body.is_empty() {
                format!("Server je odbio pristup (HTTP {status}).")
            } else {
                body
            },
        });
    }
    if !(200..300).contains(&status) {
        let body = resp.text().await.unwrap_or_default();
        return Err(CoreError::Http {
            status,
            message: body,
        });
    }

    let health: HealthResponse = resp
        .json()
        .await
        .map_err(|e| CoreError::Protocol(format!("Neispravan /api/v2/health odgovor: {e}")))?;

    let server_env = health.environment.trim().to_ascii_lowercase();
    if server_env != expected_channel.as_str() {
        return Err(CoreError::EnvironmentMismatch {
            expected: expected_channel.as_str().to_string(),
            actual: if server_env.is_empty() {
                "missing".to_string()
            } else {
                server_env
            },
            reason: format!(
                "FAIL-CLOSED: očekivan kanal '{}', server je vratio '{}'.",
                expected_channel, health.environment
            ),
        });
    }

    if health.protocol_version.trim() != PROTOCOL_VERSION {
        return Err(CoreError::Protocol(format!(
            "Nepodržana verzija protokola '{}', očekivana '{PROTOCOL_VERSION}'.",
            health.protocol_version
        )));
    }

    Ok(health)
}
