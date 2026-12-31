use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CLIENT_SYSTEM: &str = "agy-serviser-v2";
pub const PROTOCOL_VERSION: &str = "2.0";

pub const HEADER_CLIENT_SYSTEM: &str = "x-client-system";
pub const HEADER_PROTOCOL_VERSION: &str = "x-protocol-version";
pub const HEADER_ENVIRONMENT: &str = "x-environment";

/// Proverava kanonski `TK-002` format `device_id`: `^dev_[0-9a-f]{12}$`.
pub fn is_valid_canonical_device_id(id: &str) -> bool {
    let Some(hex) = id.strip_prefix("dev_") else {
        return false;
    };
    hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Proverava format radnog naloga (`WO-...`).
pub fn is_valid_work_order_id(id: &str) -> bool {
    id.starts_with("WO-") && id.len() > 3
}

/// `GET /api/v2/health` odgovor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthResponse {
    pub service: String,
    pub environment: String,
    pub protocol_version: String,
    #[serde(default)]
    pub pairing_enabled: bool,
    #[serde(default)]
    pub ai_pool_status: String,
    #[serde(default)]
    pub server_time: Option<DateTime<Utc>>,
}

/// Opis diska u `hardware_fingerprint`.
///
/// Važno (`TK-002`): **serijski broj diska nikada ne ulazi u otisak** niti u predloge povezivanja.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DiskFingerprint {
    pub model: String,
    pub bus: String,
    pub size_gb: u64,
}

/// Prošireni `TK-002` hardverski otisak (svih 8 komponenti + metapodaci, bez SN diska).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HardwareFingerprint {
    pub manufacturer: String,
    pub model: String,
    pub device_tag_hint: String,
    pub serial_number: String,
    pub is_generic_serial: bool,
    pub smbios_uuid: Option<String>,
    pub baseboard_serial: Option<String>,
    pub baseboard_product: Option<String>,
    pub bios_version: Option<String>,
    pub cpu: String,
    pub ram_gb: f64,
    pub gpu: Option<String>,
    pub battery: Option<String>,
    pub os_version: String,
    #[serde(default)]
    pub disks: Vec<DiskFingerprint>,
    #[serde(default)]
    pub mac_addresses: Vec<String>,
}

/// `POST /api/v2/pairing/init` zahtev.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingInitRequest {
    pub client_version: String,
    pub client_mode: ClientMode,
    pub hardware_fingerprint: HardwareFingerprint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientMode {
    Cli,
    Gui,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatchedDeviceHint {
    #[serde(default)]
    pub is_known_device: bool,
    #[serde(default)]
    pub active_sessions_count: u32,
    #[serde(default)]
    pub match_type: Option<String>,
    #[serde(default)]
    pub is_generic_serial: Option<bool>,
    #[serde(default)]
    pub link_status: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
}

impl MatchedDeviceHint {
    pub fn is_known(&self) -> bool {
        self.is_known_device
            || self
                .match_type
                .as_deref()
                .is_some_and(|m| !m.eq_ignore_ascii_case("none") && !m.is_empty())
            || self
                .link_status
                .as_deref()
                .is_some_and(|s| !s.eq_ignore_ascii_case("NEW") && !s.is_empty())
    }
}

/// `POST /api/v2/pairing/init` odgovor (`201 Created`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingInitResponse {
    pub poll_id: String,
    pub pairing_code: String,
    pub expires_at: DateTime<Utc>,
    #[serde(default = "default_poll_interval_ms")]
    pub poll_interval_ms: u64,
    #[serde(default)]
    pub matched_device_hint: Option<MatchedDeviceHint>,
}

fn default_poll_interval_ms() -> u64 {
    2000
}

/// `GET /api/v2/pairing/{poll_id}/status` odgovor.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum PairingStatusResponse {
    Pending {
        expires_at: DateTime<Utc>,
    },
    Approved {
        session_token: String,
        #[serde(default)]
        token_expires_at: Option<DateTime<Utc>>,
        session_id: String,
        device_id: String,
        #[serde(default)]
        work_order_id: Option<String>,
        device_display_name: String,
        technician_display_name: String,
        #[serde(default)]
        is_resumed_session: bool,
        #[serde(default)]
        previous_interventions_count: u32,
        ws_url: String,
    },
    Rejected {
        #[serde(default)]
        reason: String,
    },
    Expired {
        #[serde(default)]
        reason: Option<String>,
    },
}

/// `POST /api/v2/sessions/{session_id}/switch-technician` zahtev.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchTechnicianRequest {
    pub reason: String,
}

/// `POST /api/v2/sessions/{session_id}/switch-technician` odgovor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitchTechnicianResponse {
    pub handoff_id: String,
    pub pairing_code: String,
    pub expires_at: DateTime<Utc>,
}

/// Način izvršavanja alata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Sync,
    AsyncJob,
}

/// Status rezultata alata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolResultStatus {
    Completed,
    Failed,
    Blocked,
    Cancelled,
    Timeout,
}

/// Odluka servisera o odobrenju komande.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Rejected,
}

/// Poruke koje klijent šalje serveru preko WebSocket-a.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ClientWsMessage {
    Resume {
        last_seq: u64,
        #[serde(default)]
        in_flight_tool_call_ids: Vec<String>,
    },
    UserMessage {
        client_msg_id: String,
        text: String,
    },
    ToolProgress {
        tool_call_id: String,
        percent: Option<u8>,
        line: String,
    },
    ToolResult {
        tool_call_id: String,
        status: ToolResultStatus,
        exit_code: Option<i32>,
        duration_ms: u64,
        truncated: bool,
        #[serde(default)]
        data: Value,
        #[serde(default)]
        stdout: String,
        #[serde(default)]
        stderr: String,
    },
    ToolApprovalResponse {
        tool_call_id: String,
        approval_id: String,
        decision: ApprovalDecision,
    },
    CancelTurn {
        turn_id: Option<String>,
        tool_call_id: Option<String>,
    },
    Heartbeat {
        client_time: DateTime<Utc>,
    },
}

/// Zajednički okvir za poruke Server -> Klijent sa monotonim `seq`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerWsEnvelope {
    #[serde(rename = "type")]
    pub event_type: String,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub payload: Value,
}

impl ServerWsEnvelope {
    pub fn decode_event(&self) -> Result<ServerWsEvent, serde_json::Error> {
        let mut obj = serde_json::Map::new();
        obj.insert("type".to_string(), Value::String(self.event_type.clone()));
        obj.insert("payload".to_string(), self.payload.clone());
        serde_json::from_value(Value::Object(obj))
    }

    pub fn from_event(seq: u64, event: &ServerWsEvent) -> Result<Self, serde_json::Error> {
        let val = serde_json::to_value(event)?;
        let event_type = val
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let payload = val.get("payload").cloned().unwrap_or(Value::Null);
        Ok(Self {
            event_type,
            seq,
            timestamp: Some(Utc::now()),
            payload,
        })
    }
}

/// Tipizirani događaji koje server šalje klijentu.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ServerWsEvent {
    SessionReady {
        session_id: String,
        device_id: String,
        #[serde(default)]
        work_order_id: Option<String>,
        device_display_name: String,
        technician_display_name: String,
        #[serde(default)]
        replayed_events: u64,
        #[serde(default)]
        active_turn_id: Option<String>,
    },
    QueueStatus {
        turn_id: String,
        state: String,
        position: u32,
        #[serde(default)]
        estimated_wait_sec: Option<u32>,
    },
    TurnStarted {
        turn_id: String,
    },
    SlotFailover {
        turn_id: String,
        reason: String,
        message: String,
    },
    AssistantDelta {
        turn_id: String,
        text: String,
    },
    AssistantDone {
        turn_id: String,
        message_id: String,
    },
    ToolCall {
        turn_id: String,
        tool_call_id: String,
        tool_name: String,
        execution_mode: ExecutionMode,
        #[serde(default = "default_tool_timeout_sec")]
        timeout_sec: u64,
        #[serde(default)]
        arguments: Value,
    },
    ToolApprovalRequest {
        turn_id: String,
        tool_call_id: String,
        approval_id: String,
        shell: String,
        command: String,
        risk_level: String,
        explanation: String,
        #[serde(default = "default_sync_mode")]
        execution_mode: ExecutionMode,
        #[serde(default = "default_cmd_timeout_sec")]
        timeout_sec: u64,
    },
    CheckpointSaved {
        #[serde(default)]
        fault_id: Option<String>,
        #[serde(default)]
        work_order_id: Option<String>,
        #[serde(default)]
        source: Option<String>,
        device_status: String,
        summary: String,
    },
    TechnicianSwitched {
        previous_technician: String,
        technician_display_name: String,
        #[serde(default)]
        rotated_session_token: Option<String>,
    },
    HeartbeatAck {
        #[serde(default)]
        server_time: Option<DateTime<Utc>>,
    },
    Error {
        code: String,
        message: String,
        #[serde(default)]
        retryable: bool,
    },
}

fn default_tool_timeout_sec() -> u64 {
    60
}

fn default_cmd_timeout_sec() -> u64 {
    120
}

fn default_sync_mode() -> ExecutionMode {
    ExecutionMode::Sync
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_device_id_validation() {
        assert!(is_valid_canonical_device_id("dev_a1b2c3d4e5f6"));
        assert!(is_valid_canonical_device_id("dev_000000000000"));
        assert!(!is_valid_canonical_device_id("dev_01JXYZ1111"));
        assert!(!is_valid_canonical_device_id("dev_A1B2C3D4E5F6"));
        assert!(!is_valid_canonical_device_id("dev_a1b2c3d4e5"));
        assert!(!is_valid_canonical_device_id("abc_a1b2c3d4e5f6"));
    }

    #[test]
    fn work_order_id_validation() {
        assert!(is_valid_work_order_id("WO-2026-0042"));
        assert!(!is_valid_work_order_id("WO-"));
        assert!(!is_valid_work_order_id("2026-0042"));
    }

    #[test]
    fn disk_fingerprint_never_has_serial_field() {
        let disk = DiskFingerprint {
            model: "SAMSUNG MZVLQ512HBLU".to_string(),
            bus: "NVMe".to_string(),
            size_gb: 512,
        };
        let json = serde_json::to_value(&disk).unwrap();
        assert!(json.get("serial").is_none());
        assert!(json.get("serial_number").is_none());
    }

    #[test]
    fn server_envelope_roundtrip_checkpoint_saved() {
        let event = ServerWsEvent::CheckpointSaved {
            fault_id: Some("flt_01JXYZ0007".to_string()),
            work_order_id: Some("WO-2026-0042".to_string()),
            source: Some("agy_v2".to_string()),
            device_status: "KVAR_POTVRDJEN".to_string(),
            summary: "NVMe SMART upozorenje.".to_string(),
        };
        let env = ServerWsEnvelope::from_event(23, &event).unwrap();
        let raw = serde_json::to_string(&env).unwrap();
        let parsed: ServerWsEnvelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed.seq, 23);
        assert_eq!(parsed.event_type, "checkpoint_saved");
        match parsed.decode_event().unwrap() {
            ServerWsEvent::CheckpointSaved {
                fault_id,
                work_order_id,
                source,
                ..
            } => {
                assert_eq!(fault_id.as_deref(), Some("flt_01JXYZ0007"));
                assert_eq!(work_order_id.as_deref(), Some("WO-2026-0042"));
                assert_eq!(source.as_deref(), Some("agy_v2"));
            }
            other => panic!("Unexpected event: {other:?}"),
        }
    }

    #[test]
    fn client_resume_message_serialization() {
        let msg = ClientWsMessage::Resume {
            last_seq: 41,
            in_flight_tool_call_ids: vec!["tc_1".to_string()],
        };
        let json = serde_json::to_value(&msg).unwrap();
        assert_eq!(json["type"], "resume");
        assert_eq!(json["payload"]["last_seq"], 41);
        assert_eq!(json["payload"]["in_flight_tool_call_ids"][0], "tc_1");
    }
}
