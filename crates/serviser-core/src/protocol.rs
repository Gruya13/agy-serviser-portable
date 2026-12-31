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

impl ClientWsMessage {
    /// Serijalizuje poruku u dualni oblik (i nested `payload` i flat polja na korenu)
    /// radi kompatibilnosti sa `PROTOCOL_V2` i živim `ServiceHub` serverom.
    pub fn to_dual_json_string(&self) -> Result<String, serde_json::Error> {
        let mut val = serde_json::to_value(self)?;
        if let Value::Object(ref mut map) = val {
            if let Some(Value::Object(payload)) = map.get("payload").cloned() {
                for (k, v) in payload {
                    if k != "type" && k != "payload" {
                        map.entry(k).or_insert(v);
                    }
                }
            }
        }
        serde_json::to_string(&val)
    }
}

/// Zajednički okvir za poruke Server -> Klijent sa monotonim `seq`.
///
/// Podržava i **nested** (`{type, seq, timestamp, payload: {...}}`) i **flat**
/// (`{type, seq, timestamp, ...polja}`) JSON poruke koje šalje `ServiceHub`.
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
    #[serde(flatten, default)]
    pub extra: serde_json::Map<String, Value>,
}

impl ServerWsEnvelope {
    pub fn decode_event(&self) -> Result<ServerWsEvent, serde_json::Error> {
        let mut body = if self.payload.is_object() {
            self.payload.clone()
        } else {
            Value::Object(self.extra.clone())
        };
        // Deduplikacija aliasa (`text` / `delta` / `content`) kad server šalje više njih odjednom.
        if let Value::Object(ref mut map) = body {
            let has_text = map.get("text").is_some_and(|v| !v.is_null());
            let has_delta = map.get("delta").is_some_and(|v| !v.is_null());
            if has_text {
                map.remove("delta");
                map.remove("content");
            } else if has_delta {
                map.remove("content");
            }
        }
        let mut obj = serde_json::Map::new();
        obj.insert("type".to_string(), Value::String(self.event_type.clone()));
        obj.insert("payload".to_string(), body);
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
            extra: serde_json::Map::new(),
        })
    }
}

/// Tipizirani događaji koje server šalje klijentu.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ServerWsEvent {
    SessionReady {
        #[serde(default)]
        session_id: String,
        #[serde(default)]
        device_id: String,
        #[serde(default)]
        work_order_id: Option<String>,
        #[serde(default)]
        device_display_name: String,
        #[serde(default)]
        technician_display_name: String,
        #[serde(default)]
        replayed_events: u64,
        #[serde(default)]
        active_turn_id: Option<String>,
    },
    QueueStatus {
        #[serde(default)]
        turn_id: String,
        #[serde(default)]
        state: String,
        #[serde(default)]
        position: u32,
        #[serde(default)]
        estimated_wait_sec: Option<u32>,
    },
    TurnStarted {
        #[serde(default)]
        turn_id: String,
    },
    SlotFailover {
        #[serde(default)]
        turn_id: String,
        #[serde(default)]
        reason: String,
        #[serde(default)]
        message: String,
    },
    AssistantDelta {
        #[serde(default)]
        turn_id: String,
        #[serde(default, alias = "delta", alias = "content")]
        text: String,
    },
    AssistantDone {
        #[serde(default)]
        turn_id: String,
        #[serde(default)]
        message_id: String,
        #[serde(default, alias = "content")]
        text: Option<String>,
    },
    ToolCall {
        #[serde(default)]
        turn_id: String,
        tool_call_id: String,
        tool_name: String,
        #[serde(default = "default_sync_mode")]
        execution_mode: ExecutionMode,
        #[serde(default = "default_tool_timeout_sec")]
        timeout_sec: u64,
        #[serde(default)]
        arguments: Value,
    },
    ToolApprovalRequest {
        #[serde(default)]
        turn_id: String,
        tool_call_id: String,
        approval_id: String,
        #[serde(default)]
        shell: String,
        command: String,
        #[serde(default)]
        risk_level: String,
        #[serde(default)]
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
        #[serde(default)]
        device_status: String,
        #[serde(default)]
        summary: String,
    },
    TechnicianSwitched {
        #[serde(default)]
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
        #[serde(default)]
        code: String,
        #[serde(default)]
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

    #[test]
    fn decodes_flat_servicehub_ws_events() {
        let samples = [
            r#"{"type":"session_ready","seq":1,"session_id":"ses_1","device_id":"dev_8e904014cf13","work_order_id":"WO-20261231-BA66C0","technician_display_name":"Marko"}"#,
            r#"{"type":"queue_status","seq":2,"turn_id":"trn_1","state":"queued","position":1}"#,
            r#"{"type":"turn_started","seq":3,"turn_id":"trn_1"}"#,
            r#"{"type":"assistant_delta","seq":4,"turn_id":"trn_1","delta":"Pozdrav!"}"#,
            r#"{"type":"assistant_done","seq":5,"turn_id":"trn_1","message_id":"msg_1","text":"Pozdrav!"}"#,
            r#"{"type":"tool_call","seq":6,"tool_call_id":"tc_1","tool_name":"disk_health"}"#,
            r#"{"type":"checkpoint_saved","seq":7,"device_status":"KVAR_POTVRDJEN","summary":"Loš SMART"}"#,
        ];

        for raw in samples {
            let env: ServerWsEnvelope = serde_json::from_str(raw).expect("parse flat envelope");
            let ev = env.decode_event().expect("decode flat event");
            match (&env.event_type[..], ev) {
                ("session_ready", ServerWsEvent::SessionReady { device_id, .. }) => {
                    assert_eq!(device_id, "dev_8e904014cf13");
                }
                ("queue_status", ServerWsEvent::QueueStatus { position, .. }) => {
                    assert_eq!(position, 1);
                }
                ("turn_started", ServerWsEvent::TurnStarted { turn_id }) => {
                    assert_eq!(turn_id, "trn_1");
                }
                ("assistant_delta", ServerWsEvent::AssistantDelta { text, .. }) => {
                    assert_eq!(text, "Pozdrav!");
                }
                ("assistant_done", ServerWsEvent::AssistantDone { text, .. }) => {
                    assert_eq!(text.as_deref(), Some("Pozdrav!"));
                }
                ("tool_call", ServerWsEvent::ToolCall { tool_name, .. }) => {
                    assert_eq!(tool_name, "disk_health");
                }
                ("checkpoint_saved", ServerWsEvent::CheckpointSaved { device_status, .. }) => {
                    assert_eq!(device_status, "KVAR_POTVRDJEN");
                }
                (other, _) => panic!("Unexpected flat event: {other}"),
            }
        }
    }

    #[test]
    fn client_dual_json_contains_both_flat_and_nested_fields() {
        let msg = ClientWsMessage::UserMessage {
            client_msg_id: "cm_123".to_string(),
            text: "Proveri disk".to_string(),
        };
        let raw = msg.to_dual_json_string().unwrap();
        let val: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["type"], "user_message");
        assert_eq!(val["client_msg_id"], "cm_123");
        assert_eq!(val["text"], "Proveri disk");
        assert_eq!(val["payload"]["client_msg_id"], "cm_123");
        assert_eq!(val["payload"]["text"], "Proveri disk");

        // I dalje se čisto deserijalizuje nazad u ClientWsMessage
        let roundtrip: ClientWsMessage = serde_json::from_str(&raw).unwrap();
        match roundtrip {
            ClientWsMessage::UserMessage { client_msg_id, text } => {
                assert_eq!(client_msg_id, "cm_123");
                assert_eq!(text, "Proveri disk");
            }
            other => panic!("Unexpected variant: {other:?}"),
        }
    }

    #[test]
    fn decodes_assistant_delta_with_both_text_and_delta_fields() {
        let raw = r#"{"turn_id":"turn_9576051565","delta":"Veza je aktivna","text":"Veza je aktivna","type":"assistant_delta","seq":6}"#;
        let env: ServerWsEnvelope = serde_json::from_str(raw).expect("parse envelope");
        match env.decode_event().expect("decode without duplicate field error") {
            ServerWsEvent::AssistantDelta { turn_id, text } => {
                assert_eq!(turn_id, "turn_9576051565");
                assert_eq!(text, "Veza je aktivna");
            }
            other => panic!("Unexpected event: {other:?}"),
        }

        let done_raw = r#"{"turn_id":"turn_9576051565","message_id":"msg_1","content":"Kraj","text":"Kraj","type":"assistant_done","seq":12}"#;
        let done_env: ServerWsEnvelope = serde_json::from_str(done_raw).expect("parse done envelope");
        match done_env.decode_event().expect("decode done without duplicate field error") {
            ServerWsEvent::AssistantDone { text, .. } => {
                assert_eq!(text.as_deref(), Some("Kraj"));
            }
            other => panic!("Unexpected event: {other:?}"),
        }
    }
}
