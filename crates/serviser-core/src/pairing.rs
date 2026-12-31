use std::time::Duration;

use chrono::{DateTime, Utc};
use http::header::{AUTHORIZATION, HeaderValue};
use reqwest::Client;
use zeroize::Zeroizing;

use crate::config::Channel;
use crate::error::{CoreError, Result};
use crate::health::build_v2_headers;
use crate::protocol::{
    ClientMode, HardwareFingerprint, PairingInitRequest, PairingInitResponse,
    PairingStatusResponse, SwitchTechnicianRequest, SwitchTechnicianResponse,
    is_valid_canonical_device_id, is_valid_work_order_id,
};

/// Kredencijali aktivne sesije — `session_token` živi **isključivo u RAM-u**
/// i briše se (zeroize) automatski pri zatvaranju sesije.
pub struct SessionCredentials {
    session_token: Zeroizing<String>,
    pub token_expires_at: DateTime<Utc>,
    pub session_id: String,
    pub device_id: String,
    pub work_order_id: String,
    pub device_display_name: String,
    pub technician_display_name: String,
    pub is_resumed_session: bool,
    pub previous_interventions_count: u32,
    pub ws_url: String,
}

impl SessionCredentials {
    pub fn token_str(&self) -> &str {
        self.session_token.as_str()
    }

    pub fn rotate_token(&mut self, new_token: String) {
        self.session_token = Zeroizing::new(new_token);
    }
}

impl std::fmt::Debug for SessionCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionCredentials")
            .field("session_token", &"<REDACTED>")
            .field("session_id", &self.session_id)
            .field("device_id", &self.device_id)
            .field("work_order_id", &self.work_order_id)
            .field("technician_display_name", &self.technician_display_name)
            .finish()
    }
}

/// Klijent za `PROTOCOL_V2` Pairing i `Switch Technician` HTTP endpointe.
#[derive(Clone)]
pub struct PairingClient {
    http: Client,
    hub_url: String,
    channel: Channel,
}

impl PairingClient {
    pub fn new(http: Client, hub_url: impl Into<String>, channel: Channel) -> Self {
        Self {
            http,
            hub_url: hub_url.into().trim_end_matches('/').to_string(),
            channel,
        }
    }

    pub fn hub_url(&self) -> &str {
        &self.hub_url
    }

    pub fn channel(&self) -> Channel {
        self.channel
    }

    pub async fn init_pairing(
        &self,
        client_mode: ClientMode,
        fingerprint: HardwareFingerprint,
    ) -> Result<PairingInitResponse> {
        let url = format!("{}/api/v2/pairing/init", self.hub_url);
        let req_body = PairingInitRequest {
            client_version: env!("CARGO_PKG_VERSION").to_string(),
            client_mode,
            hardware_fingerprint: fingerprint,
        };

        let resp = self
            .http
            .post(&url)
            .headers(build_v2_headers(self.channel))
            .json(&req_body)
            .send()
            .await
            .map_err(|e| CoreError::Unreachable(format!("{url}: {e}")))?;

        let status = resp.status().as_u16();
        check_common_http_errors(status, self.channel, &resp).await?;

        let parsed: PairingInitResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::Protocol(format!("Neispravan pairing/init odgovor: {e}")))?;
        Ok(parsed)
    }

    pub async fn poll_status(&self, poll_id: &str) -> Result<PairingStatusResponse> {
        let url = format!("{}/api/v2/pairing/{poll_id}/status", self.hub_url);
        let resp = self
            .http
            .get(&url)
            .headers(build_v2_headers(self.channel))
            .send()
            .await
            .map_err(|e| CoreError::Unreachable(format!("{url}: {e}")))?;

        let status = resp.status().as_u16();
        if status == 410 {
            return Err(CoreError::PairingFailed {
                status: "consumed".to_string(),
                reason: "Token sesije je već jednokratno preuzet (HTTP 410 Gone).".to_string(),
            });
        }
        check_common_http_errors(status, self.channel, &resp).await?;

        let parsed: PairingStatusResponse = resp
            .json()
            .await
            .map_err(|e| CoreError::Protocol(format!("Neispravan pairing/status odgovor: {e}")))?;
        Ok(parsed)
    }

    /// Čeka odobrenje pairing zahteva do isteka `expires_at` i validira `TK-002` `dev_<12 hex>` i `WO-...`.
    pub async fn wait_for_approval(&self, init: &PairingInitResponse) -> Result<SessionCredentials> {
        let interval = Duration::from_millis(init.poll_interval_ms.clamp(100, 5000));
        loop {
            if Utc::now() >= init.expires_at {
                return Err(CoreError::PairingExpired);
            }

            match self.poll_status(&init.poll_id).await? {
                PairingStatusResponse::Pending { .. } => {
                    tokio::time::sleep(interval).await;
                }
                PairingStatusResponse::Approved {
                    session_token,
                    token_expires_at,
                    session_id,
                    device_id,
                    work_order_id,
                    device_display_name,
                    technician_display_name,
                    is_resumed_session,
                    previous_interventions_count,
                    ws_url,
                } => {
                    if !is_valid_canonical_device_id(&device_id) {
                        return Err(CoreError::Protocol(format!(
                            "Server je vratio nekanonski device_id '{device_id}' (očekivan TK-002 format dev_<12 hex>)."
                        )));
                    }
                    if !is_valid_work_order_id(&work_order_id) {
                        return Err(CoreError::Protocol(format!(
                            "Server je vratio neispravan work_order_id '{work_order_id}' (očekivan format WO-...)."
                        )));
                    }
                    return Ok(SessionCredentials {
                        session_token: Zeroizing::new(session_token),
                        token_expires_at,
                        session_id,
                        device_id,
                        work_order_id,
                        device_display_name,
                        technician_display_name,
                        is_resumed_session,
                        previous_interventions_count,
                        ws_url,
                    });
                }
                PairingStatusResponse::Rejected { reason } => {
                    return Err(CoreError::PairingFailed {
                        status: "rejected".to_string(),
                        reason,
                    });
                }
                PairingStatusResponse::Expired { reason } => {
                    return Err(CoreError::PairingFailed {
                        status: "expired".to_string(),
                        reason: reason.unwrap_or_else(|| "Pairing kod je istekao.".to_string()),
                    });
                }
            }
        }
    }

    pub async fn request_switch_technician(
        &self,
        creds: &SessionCredentials,
        reason: &str,
    ) -> Result<SwitchTechnicianResponse> {
        let url = format!(
            "{}/api/v2/sessions/{}/switch-technician",
            self.hub_url, creds.session_id
        );
        let mut headers = build_v2_headers(self.channel);
        let auth_val = HeaderValue::from_str(&format!("Bearer {}", creds.token_str()))
            .map_err(|e| CoreError::Protocol(format!("Neispravan token format: {e}")))?;
        headers.insert(AUTHORIZATION, auth_val);

        let resp = self
            .http
            .post(&url)
            .headers(headers)
            .json(&SwitchTechnicianRequest {
                reason: reason.to_string(),
            })
            .send()
            .await
            .map_err(|e| CoreError::Unreachable(format!("{url}: {e}")))?;

        let status = resp.status().as_u16();
        check_common_http_errors(status, self.channel, &resp).await?;

        let parsed: SwitchTechnicianResponse = resp.json().await.map_err(|e| {
            CoreError::Protocol(format!("Neispravan switch-technician odgovor: {e}"))
        })?;
        Ok(parsed)
    }
}

async fn check_common_http_errors(
    status: u16,
    expected_channel: Channel,
    resp: &reqwest::Response,
) -> Result<()> {
    let _ = resp;
    if (200..300).contains(&status) {
        return Ok(());
    }
    match status {
        409 => Err(CoreError::EnvironmentMismatch {
            expected: expected_channel.as_str().to_string(),
            actual: "mismatch".to_string(),
            reason: "Server je odbio zahtev zbog neslaganja okruženja (HTTP 409).".to_string(),
        }),
        401 => Err(CoreError::Unauthorized {
            status,
            reason: "Nevažeći ili istekao token sesije.".to_string(),
        }),
        403 => Err(CoreError::ScopeViolation {
            status,
            reason: "Pristup van dozvoljenog uređaja/sesije je odbijen.".to_string(),
        }),
        _ => Err(CoreError::Http {
            status,
            message: format!("Neočekivan HTTP status {status}."),
        }),
    }
}
