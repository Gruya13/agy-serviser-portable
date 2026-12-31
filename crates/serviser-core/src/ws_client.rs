use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, HeaderValue};
use tokio::sync::{Mutex, mpsc};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;

use crate::config::Channel;
use crate::error::{CoreError, Result};
use crate::pairing::SessionCredentials;
use crate::protocol::{
    ApprovalDecision, CLIENT_SYSTEM, ClientWsMessage, ExecutionMode, HEADER_CLIENT_SYSTEM,
    HEADER_ENVIRONMENT, HEADER_PROTOCOL_VERSION, PROTOCOL_VERSION, ServerWsEnvelope,
    ServerWsEvent, ToolResultStatus,
};
use crate::tools::safety::{SafetyVerdict, check_command_safety};
use crate::tools::{ProgressUpdate, ToolExecutor};

/// Komande koje UI (CLI ili budući GUI) šalje aktivnoj WS sesiji.
#[derive(Debug, Clone)]
pub enum ClientCommand {
    SendUserMessage(String),
    RespondApproval {
        approval_id: String,
        decision: ApprovalDecision,
    },
    CancelTurn {
        turn_id: Option<String>,
        tool_call_id: Option<String>,
    },
    TechnicianSwitchedLocal {
        name: String,
    },
    Shutdown,
}

/// Događaji koje WS sesija šalje ka UI sloju.
#[derive(Debug, Clone)]
pub enum SessionUiEvent {
    Connected {
        reconnected: bool,
    },
    Disconnected {
        reason: String,
        retrying_in_ms: u64,
    },
    SessionReady {
        session_id: String,
        device_id: String,
        work_order_id: String,
        device_display_name: String,
        technician_display_name: String,
        replayed_events: u64,
    },
    QueueStatus {
        turn_id: String,
        state: String,
        position: u32,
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
        fallback_text: Option<String>,
    },
    ToolStarted {
        tool_call_id: String,
        tool_name: String,
        execution_mode: ExecutionMode,
    },
    ToolProgress {
        tool_call_id: String,
        percent: Option<u8>,
        line: String,
    },
    ToolFinished {
        tool_call_id: String,
        tool_name: String,
        status: ToolResultStatus,
    },
    ApprovalRequired {
        turn_id: String,
        tool_call_id: String,
        approval_id: String,
        shell: String,
        command: String,
        risk_level: String,
        explanation: String,
    },
    CommandAutoBlocked {
        tool_call_id: String,
        command: String,
        reason: String,
    },
    CheckpointSaved {
        fault_id: String,
        work_order_id: String,
        source: String,
        device_status: String,
        summary: String,
    },
    TechnicianSwitched {
        previous_technician: String,
        technician_display_name: String,
    },
    ServerError {
        code: String,
        message: String,
        retryable: bool,
    },
    SessionEnded {
        reason: String,
    },
}

#[derive(Debug, Clone)]
struct PendingApproval {
    tool_call_id: String,
    shell: String,
    command: String,
    execution_mode: ExecutionMode,
    timeout_sec: u64,
}

#[derive(Debug, Clone)]
pub struct WsClientOptions {
    pub heartbeat_interval: Duration,
    pub reconnect_backoff: Duration,
    pub max_reconnect_attempts: u32,
}

impl Default for WsClientOptions {
    fn default() -> Self {
        Self {
            heartbeat_interval: Duration::from_secs(15),
            reconnect_backoff: Duration::from_millis(400),
            max_reconnect_attempts: 10,
        }
    }
}

/// Pokreće životni ciklus WebSocket sesije sa automatskim `reconnect` + `resume` i idempotentnim alatima.
pub async fn run_ws_session(
    creds: Arc<Mutex<SessionCredentials>>,
    channel: Channel,
    executor: ToolExecutor,
    options: WsClientOptions,
    mut cmd_rx: mpsc::UnboundedReceiver<ClientCommand>,
    ui_tx: mpsc::UnboundedSender<SessionUiEvent>,
) -> Result<()> {
    let mut last_seq: u64 = 0;
    let mut attempt: u32 = 0;
    let mut is_reconnect = false;
    let pending_approvals: Arc<Mutex<HashMap<String, PendingApproval>>> =
        Arc::new(Mutex::new(HashMap::new()));

    loop {
        let (ws_url, token) = {
            let guard = creds.lock().await;
            (guard.ws_url.clone(), guard.token_str().to_string())
        };

        let mut request = ws_url
            .into_client_request()
            .map_err(|e| CoreError::WebSocket(format!("Neispravan WS URL: {e}")))?;
        let headers = request.headers_mut();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}"))
                .map_err(|e| CoreError::WebSocket(format!("Neispravan token: {e}")))?,
        );
        headers.insert(HEADER_CLIENT_SYSTEM, HeaderValue::from_static(CLIENT_SYSTEM));
        headers.insert(
            HEADER_PROTOCOL_VERSION,
            HeaderValue::from_static(PROTOCOL_VERSION),
        );
        headers.insert(
            HEADER_ENVIRONMENT,
            HeaderValue::from_static(channel.as_str()),
        );

        let stream = match connect_async(request).await {
            Ok((ws, _)) => {
                attempt = 0;
                ws
            }
            Err(e) => {
                attempt += 1;
                if attempt > options.max_reconnect_attempts {
                    let msg = format!("WS konekcija nije uspela posle {attempt} pokušaja: {e}");
                    let _ = ui_tx.send(SessionUiEvent::SessionEnded {
                        reason: msg.clone(),
                    });
                    return Err(CoreError::WebSocket(msg));
                }
                let delay = options.reconnect_backoff * attempt.min(5);
                let _ = ui_tx.send(SessionUiEvent::Disconnected {
                    reason: format!("{e}"),
                    retrying_in_ms: delay.as_millis() as u64,
                });
                tokio::time::sleep(delay).await;
                is_reconnect = true;
                continue;
            }
        };

        let _ = ui_tx.send(SessionUiEvent::Connected {
            reconnected: is_reconnect,
        });

        let (mut ws_sink, mut ws_stream) = stream.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<ClientWsMessage>();
        let (progress_tx, mut progress_rx) = mpsc::unbounded_channel::<ProgressUpdate>();

        // Odmah pošalji `resume` sa `last_seq` i aktivnim async alatima (`RES-01`).
        let resume_msg = ClientWsMessage::Resume {
            last_seq,
            in_flight_tool_call_ids: executor.in_flight_ids().await,
        };
        let _ = out_tx.send(resume_msg);

        let mut hb_interval = tokio::time::interval(options.heartbeat_interval);
        hb_interval.tick().await; // preskoči inicijalni trenutni tick

        let mut shutdown_requested = false;
        let disconnect_reason: String;

        loop {
            tokio::select! {
                _ = hb_interval.tick() => {
                    let hb = ClientWsMessage::Heartbeat { client_time: Utc::now() };
                    if send_json_ws(&mut ws_sink, &hb).await.is_err() {
                        disconnect_reason = "Greška slanja heartbeat-a".to_string();
                        break;
                    }
                }
                Some(msg) = out_rx.recv() => {
                    if send_json_ws(&mut ws_sink, &msg).await.is_err() {
                        disconnect_reason = "Greška slanja WS poruke".to_string();
                        break;
                    }
                }
                Some(prog) = progress_rx.recv() => {
                    let _ = ui_tx.send(SessionUiEvent::ToolProgress {
                        tool_call_id: prog.tool_call_id.clone(),
                        percent: prog.percent,
                        line: prog.line.clone(),
                    });
                    let ws_prog = ClientWsMessage::ToolProgress {
                        tool_call_id: prog.tool_call_id,
                        percent: prog.percent,
                        line: prog.line,
                    };
                    if send_json_ws(&mut ws_sink, &ws_prog).await.is_err() {
                        disconnect_reason = "Greška slanja tool_progress".to_string();
                        break;
                    }
                }
                maybe_cmd = cmd_rx.recv() => {
                    match maybe_cmd {
                        Some(ClientCommand::SendUserMessage(text)) => {
                            let ws_msg = ClientWsMessage::UserMessage {
                                client_msg_id: format!("cm_{}", Uuid::new_v4().simple()),
                                text,
                            };
                            let _ = out_tx.send(ws_msg);
                        }
                        Some(ClientCommand::RespondApproval { approval_id, decision }) => {
                            if let Some(pending) = pending_approvals.lock().await.remove(&approval_id) {
                                let _ = out_tx.send(ClientWsMessage::ToolApprovalResponse {
                                    tool_call_id: pending.tool_call_id.clone(),
                                    approval_id,
                                    decision,
                                });
                                if decision == ApprovalDecision::Approved {
                                    let exec = executor.clone();
                                    let out_tx_c = out_tx.clone();
                                    let prog_tx_c = progress_tx.clone();
                                    let ui_tx_c = ui_tx.clone();
                                    tokio::spawn(async move {
                                        let _ = ui_tx_c.send(SessionUiEvent::ToolStarted {
                                            tool_call_id: pending.tool_call_id.clone(),
                                            tool_name: "run_command".to_string(),
                                            execution_mode: pending.execution_mode,
                                        });
                                        let res = exec.execute_approved_command(
                                            &pending.tool_call_id,
                                            &pending.shell,
                                            &pending.command,
                                            pending.timeout_sec,
                                            Some(prog_tx_c),
                                        ).await;
                                        let _ = ui_tx_c.send(SessionUiEvent::ToolFinished {
                                            tool_call_id: pending.tool_call_id.clone(),
                                            tool_name: "run_command".to_string(),
                                            status: res.status,
                                        });
                                        let _ = out_tx_c.send(ClientWsMessage::ToolResult {
                                            tool_call_id: pending.tool_call_id,
                                            status: res.status,
                                            exit_code: res.exit_code,
                                            duration_ms: res.duration_ms,
                                            truncated: res.truncated,
                                            data: res.data,
                                            stdout: res.stdout,
                                            stderr: res.stderr,
                                        });
                                    });
                                } else {
                                    executor.mark_completed(&pending.tool_call_id).await;
                                }
                            }
                        }
                        Some(ClientCommand::CancelTurn { turn_id, tool_call_id }) => {
                            if let Some(ref tc) = tool_call_id {
                                let _ = executor.cancel(tc).await;
                            }
                            let _ = out_tx.send(ClientWsMessage::CancelTurn { turn_id, tool_call_id });
                        }
                        Some(ClientCommand::TechnicianSwitchedLocal { .. }) => {}
                        Some(ClientCommand::Shutdown) | None => {
                            shutdown_requested = true;
                            let _ = ws_sink.send(Message::Close(None)).await;
                            disconnect_reason = "Sesija zatvorena.".to_string();
                            break;
                        }
                    }
                }
                ws_item = ws_stream.next() => {
                    match ws_item {
                        Some(Ok(Message::Text(text))) => {
                            match serde_json::from_str::<ServerWsEnvelope>(&text) {
                                Ok(env) => {
                                    if env.seq > last_seq {
                                        last_seq = env.seq;
                                    }
                                    match env.decode_event() {
                                        Ok(ev) => {
                                            handle_server_event(
                                                ev,
                                                &creds,
                                                &executor,
                                                &pending_approvals,
                                                &out_tx,
                                                &progress_tx,
                                                &ui_tx,
                                            )
                                            .await;
                                        }
                                        Err(e) => {
                                            let preview: String = text.chars().take(220).collect();
                                            tracing::warn!(
                                                event_type = %env.event_type,
                                                error = %e,
                                                raw = %preview,
                                                "Nepoznat ili nepotpun ServerWsEvent format"
                                            );
                                            let _ = ui_tx.send(SessionUiEvent::ServerError {
                                                code: "WS_PARSE_WARN".to_string(),
                                                message: format!(
                                                    "Događaj '{}' nije uspešno parsiran: {e} | {preview}",
                                                    env.event_type
                                                ),
                                                retryable: true,
                                            });
                                        }
                                    }
                                }
                                Err(e) => {
                                    let preview: String = text.chars().take(220).collect();
                                    tracing::warn!(error = %e, raw = %preview, "Neispravan WS envelope JSON");
                                    let _ = ui_tx.send(SessionUiEvent::ServerError {
                                        code: "WS_PARSE_WARN".to_string(),
                                        message: format!("Neispravan WS JSON okvir: {e} | {preview}"),
                                        retryable: true,
                                    });
                                }
                            }
                        }
                        Some(Ok(Message::Ping(data))) => {
                            let _ = ws_sink.send(Message::Pong(data)).await;
                        }
                        Some(Ok(Message::Close(_))) => {
                            disconnect_reason = "Server je zatvorio WS vezu.".to_string();
                            break;
                        }
                        Some(Ok(_)) => {}
                        Some(Err(e)) => {
                            disconnect_reason = format!("WS greška: {e}");
                            break;
                        }
                        None => {
                            disconnect_reason = "WS stream je prekinut.".to_string();
                            break;
                        }
                    }
                }
            }
        }

        if shutdown_requested {
            let _ = ui_tx.send(SessionUiEvent::SessionEnded {
                reason: disconnect_reason,
            });
            return Ok(());
        }

        is_reconnect = true;
        let delay = options.reconnect_backoff;
        let _ = ui_tx.send(SessionUiEvent::Disconnected {
            reason: disconnect_reason,
            retrying_in_ms: delay.as_millis() as u64,
        });
        tokio::time::sleep(delay).await;
    }
}

async fn send_json_ws<S>(sink: &mut S, msg: &ClientWsMessage) -> std::result::Result<(), ()>
where
    S: futures_util::Sink<Message> + Unpin,
{
    let text = serde_json::to_string(msg).map_err(|_| ())?;
    sink.send(Message::Text(text.into())).await.map_err(|_| ())
}

async fn handle_server_event(
    event: ServerWsEvent,
    creds: &Arc<Mutex<SessionCredentials>>,
    executor: &ToolExecutor,
    pending_approvals: &Arc<Mutex<HashMap<String, PendingApproval>>>,
    out_tx: &mpsc::UnboundedSender<ClientWsMessage>,
    progress_tx: &mpsc::UnboundedSender<ProgressUpdate>,
    ui_tx: &mpsc::UnboundedSender<SessionUiEvent>,
) {
    match event {
        ServerWsEvent::SessionReady {
            session_id,
            device_id,
            work_order_id,
            device_display_name,
            technician_display_name,
            replayed_events,
            ..
        } => {
            let _ = ui_tx.send(SessionUiEvent::SessionReady {
                session_id,
                device_id,
                work_order_id: work_order_id.unwrap_or_default(),
                device_display_name,
                technician_display_name,
                replayed_events,
            });
        }
        ServerWsEvent::QueueStatus {
            turn_id,
            state,
            position,
            estimated_wait_sec,
        } => {
            let _ = ui_tx.send(SessionUiEvent::QueueStatus {
                turn_id,
                state,
                position,
                estimated_wait_sec,
            });
        }
        ServerWsEvent::TurnStarted { turn_id } => {
            let _ = ui_tx.send(SessionUiEvent::TurnStarted { turn_id });
        }
        ServerWsEvent::SlotFailover {
            turn_id,
            reason,
            message,
        } => {
            let _ = ui_tx.send(SessionUiEvent::SlotFailover {
                turn_id,
                reason,
                message,
            });
        }
        ServerWsEvent::AssistantDelta { turn_id, text } => {
            let _ = ui_tx.send(SessionUiEvent::AssistantDelta { turn_id, text });
        }
        ServerWsEvent::AssistantDone {
            turn_id,
            message_id,
            text,
        } => {
            let _ = ui_tx.send(SessionUiEvent::AssistantDone {
                turn_id,
                message_id,
                fallback_text: text,
            });
        }
        ServerWsEvent::ToolCall {
            tool_call_id,
            tool_name,
            execution_mode,
            timeout_sec,
            ..
        } => {
            // Idempotentnost (`RES-01`): ne izvršavaj ponovo već završen ili aktivan `tool_call_id`.
            if executor.is_completed(&tool_call_id).await {
                return;
            }
            if executor
                .in_flight_ids()
                .await
                .iter()
                .any(|id| id == &tool_call_id)
            {
                return;
            }

            let _ = ui_tx.send(SessionUiEvent::ToolStarted {
                tool_call_id: tool_call_id.clone(),
                tool_name: tool_name.clone(),
                execution_mode,
            });

            let exec = executor.clone();
            let out_tx_c = out_tx.clone();
            let prog_tx_c = if execution_mode == ExecutionMode::AsyncJob {
                Some(progress_tx.clone())
            } else {
                None
            };
            let ui_tx_c = ui_tx.clone();

            tokio::spawn(async move {
                let res = exec
                    .execute_builtin(&tool_call_id, &tool_name, timeout_sec, prog_tx_c)
                    .await;
                let _ = ui_tx_c.send(SessionUiEvent::ToolFinished {
                    tool_call_id: tool_call_id.clone(),
                    tool_name,
                    status: res.status,
                });
                let _ = out_tx_c.send(ClientWsMessage::ToolResult {
                    tool_call_id,
                    status: res.status,
                    exit_code: res.exit_code,
                    duration_ms: res.duration_ms,
                    truncated: res.truncated,
                    data: res.data,
                    stdout: res.stdout,
                    stderr: res.stderr,
                });
            });
        }
        ServerWsEvent::ToolApprovalRequest {
            turn_id,
            tool_call_id,
            approval_id,
            shell,
            command,
            risk_level,
            explanation,
            execution_mode,
            timeout_sec,
        } => {
            if executor.is_completed(&tool_call_id).await {
                return;
            }

            // Hard-block filter (`SEC-05`) se pokreće PRE prikaza odobrenja serviseru!
            if let SafetyVerdict::HardBlocked(reason) = check_command_safety(&command) {
                executor.mark_completed(&tool_call_id).await;
                let _ = ui_tx.send(SessionUiEvent::CommandAutoBlocked {
                    tool_call_id: tool_call_id.clone(),
                    command,
                    reason: reason.clone(),
                });
                let _ = out_tx.send(ClientWsMessage::ToolResult {
                    tool_call_id,
                    status: ToolResultStatus::Blocked,
                    exit_code: None,
                    duration_ms: 0,
                    truncated: false,
                    data: serde_json::json!({ "blocked_reason": reason }),
                    stdout: String::new(),
                    stderr: format!("TOOL_BLOCKED_BY_POLICY: {reason}"),
                });
                return;
            }

            pending_approvals.lock().await.insert(
                approval_id.clone(),
                PendingApproval {
                    tool_call_id: tool_call_id.clone(),
                    shell: shell.clone(),
                    command: command.clone(),
                    execution_mode,
                    timeout_sec,
                },
            );
            let _ = ui_tx.send(SessionUiEvent::ApprovalRequired {
                turn_id,
                tool_call_id,
                approval_id,
                shell,
                command,
                risk_level,
                explanation,
            });
        }
        ServerWsEvent::CheckpointSaved {
            fault_id,
            work_order_id,
            source,
            device_status,
            summary,
        } => {
            let _ = ui_tx.send(SessionUiEvent::CheckpointSaved {
                fault_id: fault_id.unwrap_or_default(),
                work_order_id: work_order_id.unwrap_or_default(),
                source: source.unwrap_or_else(|| "agy_v2".to_string()),
                device_status,
                summary,
            });
        }
        ServerWsEvent::HeartbeatAck { .. } => {}
        ServerWsEvent::TechnicianSwitched {
            previous_technician,
            technician_display_name,
            rotated_session_token,
        } => {
            {
                let mut guard = creds.lock().await;
                guard.technician_display_name = technician_display_name.clone();
                if let Some(new_tok) = rotated_session_token {
                    guard.rotate_token(new_tok);
                }
            }
            let _ = ui_tx.send(SessionUiEvent::TechnicianSwitched {
                previous_technician,
                technician_display_name,
            });
        }
        ServerWsEvent::Error {
            code,
            message,
            retryable,
        } => {
            let _ = ui_tx.send(SessionUiEvent::ServerError {
                code,
                message,
                retryable,
            });
        }
    }
}
