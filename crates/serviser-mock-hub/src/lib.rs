use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use serviser_core::config::Channel;
use serviser_core::protocol::{
    ApprovalDecision, ClientWsMessage, ExecutionMode, HEADER_ENVIRONMENT, HealthResponse,
    MatchedDeviceHint, PROTOCOL_VERSION, PairingInitRequest, PairingInitResponse,
    PairingStatusResponse, ServerWsEnvelope, ServerWsEvent, SwitchTechnicianRequest,
    SwitchTechnicianResponse, ToolResultStatus,
};
use tokio::net::TcpListener;
use tokio::sync::{Mutex, mpsc, oneshot};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct MockHubOptions {
    pub environment: Channel,
    pub auto_approve: bool,
    pub approve_delay_ms: u64,
}

impl Default for MockHubOptions {
    fn default() -> Self {
        Self {
            environment: Channel::Staging,
            auto_approve: true,
            approve_delay_ms: 50,
        }
    }
}

#[derive(Debug, Clone)]
struct PairingRecord {
    pairing_code: String,
    expires_at: DateTime<Utc>,
    status: PairingState,
    consumed: bool,
    device_display_name: String,
    device_id: String,
    work_order_id: String,
    technician_display_name: String,
    session_id: String,
    session_token: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PairingState {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug)]
struct SessionRecord {
    session_token: String,
    device_id: String,
    work_order_id: String,
    device_display_name: String,
    technician_display_name: String,
    seq: u64,
    events: Vec<ServerWsEnvelope>,
    active_tx: Option<mpsc::UnboundedSender<ServerWsEnvelope>>,
    drop_simulated: bool,
    pub received_results: Vec<(String, ToolResultStatus)>,
    pub received_progress: Vec<(String, Option<u8>, String)>,
    pub received_approvals: Vec<(String, ApprovalDecision)>,
    pub received_cancels: Vec<Option<String>>,
    pub tool_call_dispatches: HashMap<String, u32>,
}

#[derive(Debug, Clone)]
struct HandoffRecord {
    session_id: String,
    pairing_code: String,
    expires_at: DateTime<Utc>,
}

pub struct MockHubState {
    pub environment: Channel,
    pub auto_approve: bool,
    pub approve_delay_ms: u64,
    pub base_url: Mutex<String>,
    pairings: Mutex<HashMap<String, PairingRecord>>,
    sessions: Mutex<HashMap<String, SessionRecord>>,
    handoffs: Mutex<HashMap<String, HandoffRecord>>,
}

impl MockHubState {
    fn new(opts: MockHubOptions) -> Self {
        Self {
            environment: opts.environment,
            auto_approve: opts.auto_approve,
            approve_delay_ms: opts.approve_delay_ms,
            base_url: Mutex::new(String::new()),
            pairings: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            handoffs: Mutex::new(HashMap::new()),
        }
    }

    pub async fn get_pairing_code(&self, poll_id: &str) -> Option<String> {
        self.pairings
            .lock()
            .await
            .get(poll_id)
            .map(|r| r.pairing_code.clone())
    }

    pub async fn reject_pairing(&self, poll_id: &str) -> bool {
        let mut pairings = self.pairings.lock().await;
        if let Some(rec) = pairings.get_mut(poll_id) {
            if rec.status == PairingState::Pending {
                rec.status = PairingState::Rejected;
                return true;
            }
        }
        false
    }

    pub async fn approve_handoff(&self, handoff_id: &str, new_technician: &str) -> bool {
        let session_id = {
            let mut handoffs = self.handoffs.lock().await;
            let Some(rec) = handoffs.remove(handoff_id) else {
                return false;
            };
            let _ = rec.pairing_code;
            let _ = rec.expires_at;
            rec.session_id
        };

        let mut sessions = self.sessions.lock().await;
        let Some(sess) = sessions.get_mut(&session_id) else {
            return false;
        };
        let prev = std::mem::replace(
            &mut sess.technician_display_name,
            new_technician.to_string(),
        );
        emit_event(
            sess,
            ServerWsEvent::TechnicianSwitched {
                previous_technician: prev,
                technician_display_name: new_technician.to_string(),
                rotated_session_token: None,
            },
        );
        true
    }

    pub async fn received_tool_results(&self, session_id: &str) -> Vec<(String, ToolResultStatus)> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .map(|s| s.received_results.clone())
            .unwrap_or_default()
    }

    pub async fn received_progress(&self, session_id: &str) -> Vec<(String, Option<u8>, String)> {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .map(|s| s.received_progress.clone())
            .unwrap_or_default()
    }

    pub async fn tool_dispatch_count(&self, session_id: &str, tool_call_id: &str) -> u32 {
        self.sessions
            .lock()
            .await
            .get(session_id)
            .and_then(|s| s.tool_call_dispatches.get(tool_call_id).copied())
            .unwrap_or(0)
    }

    pub async fn register_external_session(
        &self,
        session_id: &str,
        device_id: &str,
        token: &str,
    ) {
        self.sessions.lock().await.insert(
            session_id.to_string(),
            SessionRecord {
                session_token: token.to_string(),
                device_id: device_id.to_string(),
                work_order_id: "WO-2026-9999".to_string(),
                device_display_name: "External Device".to_string(),
                technician_display_name: "Drugi Serviser".to_string(),
                seq: 0,
                events: Vec::new(),
                active_tx: None,
                drop_simulated: false,
                received_results: Vec::new(),
                received_progress: Vec::new(),
                received_approvals: Vec::new(),
                received_cancels: Vec::new(),
                tool_call_dispatches: HashMap::new(),
            },
        );
    }

    pub async fn force_close_session_ws(&self, session_id: &str) {
        if let Some(sess) = self.sessions.lock().await.get_mut(session_id) {
            sess.active_tx = None;
        }
    }
}

pub struct MockHubHandle {
    pub base_url: String,
    pub ws_base_url: String,
    pub state: Arc<MockHubState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl MockHubHandle {
    pub fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub async fn start_mock_hub(bind_addr: SocketAddr, opts: MockHubOptions) -> MockHubHandle {
    let state = Arc::new(MockHubState::new(opts));
    let app = Router::new()
        .route("/api/v2/health", get(handle_health))
        .route("/api/v2/pairing/init", post(handle_pairing_init))
        .route("/api/v2/pairing/{poll_id}/status", get(handle_pairing_status))
        .route(
            "/api/v2/sessions/{session_id}/switch-technician",
            post(handle_switch_technician),
        )
        .route("/api/v2/sessions/{session_id}/stream", get(handle_ws))
        .with_state(state.clone());

    let listener = TcpListener::bind(bind_addr).await.expect("bind mock hub");
    let local_addr = listener.local_addr().expect("local addr");
    let base_url = format!("http://{local_addr}");
    let ws_base_url = format!("ws://{local_addr}");
    *state.base_url.lock().await = base_url.clone();

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = shutdown_rx.await;
            })
            .await;
    });

    MockHubHandle {
        base_url,
        ws_base_url,
        state,
        shutdown_tx: Some(shutdown_tx),
    }
}

fn check_env_header(headers: &HeaderMap, expected: Channel) -> Option<Response> {
    if let Some(val) = headers.get(HEADER_ENVIRONMENT).and_then(|v| v.to_str().ok()) {
        if val.trim().to_ascii_lowercase() != expected.as_str() {
            return Some(
                (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "code": "ENV_MISMATCH",
                        "message": format!("Server je '{expected}', zahtev je '{val}'.")
                    })),
                )
                    .into_response(),
            );
        }
    }
    None
}

async fn handle_health(State(state): State<Arc<MockHubState>>, headers: HeaderMap) -> Response {
    if let Some(err) = check_env_header(&headers, state.environment) {
        return err;
    }
    (
        StatusCode::OK,
        Json(HealthResponse {
            service: "servicehub-mock".to_string(),
            environment: state.environment.as_str().to_string(),
            protocol_version: PROTOCOL_VERSION.to_string(),
            pairing_enabled: true,
            ai_pool_status: "available".to_string(),
            server_time: Some(Utc::now()),
        }),
    )
        .into_response()
}

async fn handle_pairing_init(
    State(state): State<Arc<MockHubState>>,
    headers: HeaderMap,
    Json(req): Json<PairingInitRequest>,
) -> Response {
    if let Some(err) = check_env_header(&headers, state.environment) {
        return err;
    }

    let fp = &req.hardware_fingerprint;
    let poll_id = format!("pr_{}", Uuid::new_v4().simple());
    let code_num = (Uuid::new_v4().as_u128() % 9000) + 1000;
    let pairing_code = format!("TK-{code_num}");
    let expires_at = Utc::now() + ChronoDuration::minutes(5);
    let device_hex = &Uuid::new_v4().simple().to_string()[..12];
    let device_id = format!("dev_{device_hex}");
    let work_order_id = format!("WO-2026-{}", code_num);
    let session_id = format!("ses_{}", &Uuid::new_v4().simple().to_string()[..12]);
    let session_token = format!("shs_v2_{}", Uuid::new_v4().simple());
    let display = if fp.is_generic_serial {
        format!("{} {} (Generički SN)", fp.manufacturer, fp.model)
    } else {
        format!("{} {} ({})", fp.manufacturer, fp.model, fp.serial_number)
    };

    state.pairings.lock().await.insert(
        poll_id.clone(),
        PairingRecord {
            pairing_code: pairing_code.clone(),
            expires_at,
            status: PairingState::Pending,
            consumed: false,
            device_display_name: display.clone(),
            device_id: device_id.clone(),
            work_order_id: work_order_id.clone(),
            technician_display_name: "Marko Petrović".to_string(),
            session_id: session_id.clone(),
            session_token: session_token.clone(),
        },
    );

    if state.auto_approve {
        let st = state.clone();
        let pid = poll_id.clone();
        let delay = state.approve_delay_ms;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let mut pairings = st.pairings.lock().await;
            if let Some(rec) = pairings.get_mut(&pid) {
                if rec.status == PairingState::Pending {
                    rec.status = PairingState::Approved;
                    st.sessions.lock().await.insert(
                        rec.session_id.clone(),
                        SessionRecord {
                            session_token: rec.session_token.clone(),
                            device_id: rec.device_id.clone(),
                            work_order_id: rec.work_order_id.clone(),
                            device_display_name: rec.device_display_name.clone(),
                            technician_display_name: rec.technician_display_name.clone(),
                            seq: 0,
                            events: Vec::new(),
                            active_tx: None,
                            drop_simulated: false,
                            received_results: Vec::new(),
                            received_progress: Vec::new(),
                            received_approvals: Vec::new(),
                            received_cancels: Vec::new(),
                            tool_call_dispatches: HashMap::new(),
                        },
                    );
                }
            }
        });
    }

    (
        StatusCode::CREATED,
        Json(PairingInitResponse {
            poll_id,
            pairing_code,
            expires_at,
            poll_interval_ms: 100,
            matched_device_hint: Some(MatchedDeviceHint {
                is_known_device: false,
                active_sessions_count: 0,
                ..Default::default()
            }),
        }),
    )
        .into_response()
}

async fn handle_pairing_status(
    State(state): State<Arc<MockHubState>>,
    headers: HeaderMap,
    Path(poll_id): Path<String>,
) -> Response {
    if let Some(err) = check_env_header(&headers, state.environment) {
        return err;
    }

    let base_url = state.base_url.lock().await.clone();
    let ws_base = base_url.replacen("http://", "ws://", 1);

    let mut pairings = state.pairings.lock().await;
    let Some(rec) = pairings.get_mut(&poll_id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "code": "PAIRING_NOT_FOUND" })),
        )
            .into_response();
    };

    if rec.consumed {
        return (
            StatusCode::GONE,
            Json(json!({ "code": "PAIRING_TOKEN_CONSUMED" })),
        )
            .into_response();
    }

    match rec.status {
        PairingState::Pending => (
            StatusCode::OK,
            Json(PairingStatusResponse::Pending {
                expires_at: rec.expires_at,
            }),
        )
            .into_response(),
        PairingState::Rejected => (
            StatusCode::OK,
            Json(PairingStatusResponse::Rejected {
                reason: "Odbijeno u mock hub-u.".to_string(),
            }),
        )
            .into_response(),
        PairingState::Approved => {
            rec.consumed = true;
            (
                StatusCode::OK,
                Json(PairingStatusResponse::Approved {
                    session_token: rec.session_token.clone(),
                    token_expires_at: Some(Utc::now() + ChronoDuration::hours(8)),
                    session_id: rec.session_id.clone(),
                    device_id: rec.device_id.clone(),
                    work_order_id: Some(rec.work_order_id.clone()),
                    device_display_name: rec.device_display_name.clone(),
                    technician_display_name: rec.technician_display_name.clone(),
                    is_resumed_session: false,
                    previous_interventions_count: 1,
                    ws_url: format!("{ws_base}/api/v2/sessions/{}/stream", rec.session_id),
                }),
            )
                .into_response()
        }
    }
}

async fn handle_switch_technician(
    State(state): State<Arc<MockHubState>>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(_req): Json<SwitchTechnicianRequest>,
) -> Response {
    if let Some(err) = check_env_header(&headers, state.environment) {
        return err;
    }

    let token = extract_bearer_token(&headers);
    let sessions = state.sessions.lock().await;
    let Some(sess) = sessions.get(&session_id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if token.as_deref() != Some(sess.session_token.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    drop(sessions);

    let handoff_id = format!("ho_{}", &Uuid::new_v4().simple().to_string()[..10]);
    let code_num = (Uuid::new_v4().as_u128() % 9000) + 1000;
    let pairing_code = format!("TK-{code_num}");
    let expires_at = Utc::now() + ChronoDuration::minutes(10);

    state.handoffs.lock().await.insert(
        handoff_id.clone(),
        HandoffRecord {
            session_id,
            pairing_code: pairing_code.clone(),
            expires_at,
        },
    );

    (
        StatusCode::CREATED,
        Json(SwitchTechnicianResponse {
            handoff_id,
            pairing_code,
            expires_at,
        }),
    )
        .into_response()
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let val = headers.get("authorization")?.to_str().ok()?;
    val.strip_prefix("Bearer ").map(|s| s.trim().to_string())
}

async fn handle_ws(
    State(state): State<Arc<MockHubState>>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    ws: WebSocketUpgrade,
) -> Response {
    if let Some(err) = check_env_header(&headers, state.environment) {
        return err;
    }
    let Some(token) = extract_bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "code": "TOKEN_INVALID_OR_EXPIRED" })),
        )
            .into_response();
    };

    let sessions = state.sessions.lock().await;
    let Some(sess) = sessions.get(&session_id) else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "code": "DEVICE_SCOPE_VIOLATION" })),
        )
            .into_response();
    };
    if sess.session_token != token {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "code": "DEVICE_SCOPE_VIOLATION" })),
        )
            .into_response();
    }
    drop(sessions);

    ws.on_upgrade(move |socket| run_ws_session(socket, state, session_id))
}

fn emit_event(sess: &mut SessionRecord, event: ServerWsEvent) {
    sess.seq += 1;
    let env = ServerWsEnvelope::from_event(sess.seq, &event).expect("serialize ws event");
    sess.events.push(env.clone());
    if let ServerWsEvent::ToolCall { tool_call_id, .. } = &event {
        *sess
            .tool_call_dispatches
            .entry(tool_call_id.clone())
            .or_insert(0) += 1;
    }
    if let Some(tx) = &sess.active_tx {
        let _ = tx.send(env);
    }
}

async fn run_ws_session(socket: WebSocket, state: Arc<MockHubState>, session_id: String) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ServerWsEnvelope>();

    {
        let mut sessions = state.sessions.lock().await;
        if let Some(sess) = sessions.get_mut(&session_id) {
            sess.active_tx = Some(out_tx.clone());
        }
    }

    let sender_task = tokio::spawn(async move {
        while let Some(env) = out_rx.recv().await {
            let Ok(text) = serde_json::to_string(&env) else {
                continue;
            };
            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = ws_rx.next().await {
        let Message::Text(raw) = msg else {
            continue;
        };
        let Ok(client_msg) = serde_json::from_str::<ClientWsMessage>(&raw) else {
            continue;
        };

        let mut should_drop = false;
        {
            let mut sessions = state.sessions.lock().await;
            let Some(sess) = sessions.get_mut(&session_id) else {
                break;
            };

            match client_msg {
                ClientWsMessage::Resume {
                    last_seq,
                    in_flight_tool_call_ids: _,
                } => {
                    let missed: Vec<ServerWsEnvelope> = sess
                        .events
                        .iter()
                        .filter(|e| e.seq > last_seq)
                        .cloned()
                        .collect();
                    let replayed = missed.len() as u64;
                    for env in missed {
                        if let Some(tx) = &sess.active_tx {
                            let _ = tx.send(env);
                        }
                    }
                    let ready = ServerWsEvent::SessionReady {
                        session_id: session_id.clone(),
                        device_id: sess.device_id.clone(),
                        work_order_id: Some(sess.work_order_id.clone()),
                        device_display_name: sess.device_display_name.clone(),
                        technician_display_name: sess.technician_display_name.clone(),
                        replayed_events: replayed,
                        active_turn_id: None,
                    };
                    emit_event(sess, ready);
                }
                ClientWsMessage::UserMessage { text, .. } => {
                    let turn_id = format!("trn_{}", &Uuid::new_v4().simple().to_string()[..8]);
                    let lower = text.to_ascii_lowercase();
                    if lower.contains("async") {
                        emit_event(
                            sess,
                            ServerWsEvent::TurnStarted {
                                turn_id: turn_id.clone(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::ToolCall {
                                turn_id,
                                tool_call_id: "tc_async_integrity_1".to_string(),
                                tool_name: "system_integrity".to_string(),
                                execution_mode: ExecutionMode::AsyncJob,
                                timeout_sec: 60,
                                arguments: json!({}),
                            },
                        );
                    } else if lower.contains("approve_danger") {
                        emit_event(
                            sess,
                            ServerWsEvent::TurnStarted {
                                turn_id: turn_id.clone(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::ToolApprovalRequest {
                                turn_id,
                                tool_call_id: "tc_danger_1".to_string(),
                                approval_id: "apr_danger_1".to_string(),
                                shell: "powershell".to_string(),
                                command: "format C: /q".to_string(),
                                risk_level: "critical".to_string(),
                                explanation: "Test hard-block zaštite.".to_string(),
                                execution_mode: ExecutionMode::Sync,
                                timeout_sec: 30,
                            },
                        );
                    } else if lower.contains("approve_safe") {
                        emit_event(
                            sess,
                            ServerWsEvent::TurnStarted {
                                turn_id: turn_id.clone(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::ToolApprovalRequest {
                                turn_id,
                                tool_call_id: "tc_safe_1".to_string(),
                                approval_id: "apr_safe_1".to_string(),
                                shell: "powershell".to_string(),
                                command: "echo diag_ok".to_string(),
                                risk_level: "low".to_string(),
                                explanation: "Bezbedna dijagnostička komanda.".to_string(),
                                execution_mode: ExecutionMode::Sync,
                                timeout_sec: 30,
                            },
                        );
                    } else if lower.contains("drop") && !sess.drop_simulated {
                        sess.drop_simulated = true;
                        emit_event(
                            sess,
                            ServerWsEvent::TurnStarted {
                                turn_id: turn_id.clone(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::ToolCall {
                                turn_id: turn_id.clone(),
                                tool_call_id: "tc_drop_disk_1".to_string(),
                                tool_name: "disk_health".to_string(),
                                execution_mode: ExecutionMode::Sync,
                                timeout_sec: 30,
                                arguments: json!({}),
                            },
                        );
                        // Zabeleži poruku dok je klijent privremeno diskonektovan radi replay testa
                        let _ = sess.active_tx.take();
                        emit_event(
                            sess,
                            ServerWsEvent::AssistantDelta {
                                turn_id: turn_id.clone(),
                                text: "Nastavljeno posle prekida mreže.".to_string(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::AssistantDone {
                                turn_id,
                                message_id: "msg_replay_1".to_string(),
                                text: None,
                            },
                        );
                        should_drop = true;
                    } else {
                        emit_event(
                            sess,
                            ServerWsEvent::QueueStatus {
                                turn_id: turn_id.clone(),
                                state: "queued".to_string(),
                                position: 2,
                                estimated_wait_sec: Some(5),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::TurnStarted {
                                turn_id: turn_id.clone(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::SlotFailover {
                                turn_id: turn_id.clone(),
                                reason: "quota_cooldown".to_string(),
                                message: "Potez prebačen na rezervni AI slot.".to_string(),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::ToolCall {
                                turn_id: turn_id.clone(),
                                tool_call_id: format!("tc_disk_{}", sess.seq),
                                tool_name: "disk_health".to_string(),
                                execution_mode: ExecutionMode::Sync,
                                timeout_sec: 60,
                                arguments: json!({}),
                            },
                        );
                        emit_event(
                            sess,
                            ServerWsEvent::AssistantDelta {
                                turn_id: turn_id.clone(),
                                text: "Analiziram SMART stanje i sistemske logove...".to_string(),
                            },
                        );
                    }
                }
                ClientWsMessage::ToolProgress {
                    tool_call_id,
                    percent,
                    line,
                } => {
                    sess.received_progress.push((tool_call_id, percent, line));
                }
                ClientWsMessage::ToolResult {
                    tool_call_id,
                    status,
                    ..
                } => {
                    sess.received_results.push((tool_call_id.clone(), status));
                    let wo = sess.work_order_id.clone();
                    let turn_id = format!("trn_done_{}", sess.seq);
                    emit_event(
                        sess,
                        ServerWsEvent::CheckpointSaved {
                            fault_id: Some(format!("flt_{}", &Uuid::new_v4().simple().to_string()[..8])),
                            work_order_id: Some(wo),
                            source: Some("agy_v2".to_string()),
                            device_status: "U_DIJAGNOSTICI".to_string(),
                            summary: format!("Alat {tool_call_id} završen ({status:?})."),
                        },
                    );
                    emit_event(
                        sess,
                        ServerWsEvent::AssistantDelta {
                            turn_id: turn_id.clone(),
                            text: format!("Rezultat alata `{tool_call_id}` primljen."),
                        },
                    );
                    emit_event(
                        sess,
                        ServerWsEvent::AssistantDone {
                            turn_id,
                            message_id: format!("msg_{}", sess.seq),
                            text: None,
                        },
                    );
                }
                ClientWsMessage::ToolApprovalResponse {
                    approval_id,
                    decision,
                    ..
                } => {
                    sess.received_approvals.push((approval_id, decision));
                }
                ClientWsMessage::CancelTurn { tool_call_id, .. } => {
                    sess.received_cancels.push(tool_call_id);
                }
                ClientWsMessage::Heartbeat { .. } => {}
            }
        }

        if should_drop {
            break;
        }
    }

    sender_task.abort();
    let _ = Value::Null;
}

#[derive(Debug, Serialize, Deserialize)]
pub struct MockHubSummary {
    pub environment: String,
    pub bind: String,
}
