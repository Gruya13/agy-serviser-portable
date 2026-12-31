use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use serviser_core::config::Channel;
use serviser_core::hardware::collect_hardware_fingerprint;
use serviser_core::health::check_health_fail_closed;
use serviser_core::pairing::PairingClient;
use serviser_core::protocol::{
    ApprovalDecision, ClientMode, ToolResultStatus, is_valid_canonical_device_id,
    is_valid_work_order_id,
};
use serviser_core::tools::ToolExecutor;
use serviser_core::ws_client::{ClientCommand, SessionUiEvent, WsClientOptions, run_ws_session};
use serviser_mock_hub::{MockHubOptions, start_mock_hub};
use tokio::sync::{Mutex, mpsc};
use tokio::time::timeout;

async fn recv_until<F>(
    rx: &mut mpsc::UnboundedReceiver<SessionUiEvent>,
    limit: Duration,
    mut pred: F,
) -> SessionUiEvent
where
    F: FnMut(&SessionUiEvent) -> bool,
{
    timeout(limit, async {
        while let Some(ev) = rx.recv().await {
            if pred(&ev) {
                return ev;
            }
        }
        panic!("UI kanal zatvoren pre očekivanog događaja");
    })
    .await
    .expect("timeout čekajući očekivani događaj")
}

#[tokio::test]
async fn sec06_fail_closed_health_blocks_env_mismatch() {
    let hub = start_mock_hub(
        "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        MockHubOptions {
            environment: Channel::Production,
            auto_approve: true,
            approve_delay_ms: 10,
        },
    )
    .await;

    let http = reqwest::Client::new();
    let err = check_health_fail_closed(&http, &hub.base_url, Channel::Staging)
        .await
        .expect_err("staging klijent mora blokirati production server");
    assert!(err.to_string().contains("409") || err.to_string().contains("Fail-closed"));

    let ok = check_health_fail_closed(&http, &hub.base_url, Channel::Production)
        .await
        .expect("production klijent prihvata production server");
    assert_eq!(ok.environment, "production");

    hub.shutdown();
}

#[tokio::test]
async fn pairing_one_time_token_and_tk002_fields() {
    let hub = start_mock_hub(
        "127.0.0.1:0".parse().unwrap(),
        MockHubOptions {
            environment: Channel::Staging,
            auto_approve: true,
            approve_delay_ms: 20,
        },
    )
    .await;

    let http = reqwest::Client::new();
    let pairing = PairingClient::new(http, &hub.base_url, Channel::Staging);
    let fp = collect_hardware_fingerprint(&[]);
    let init = pairing.init_pairing(ClientMode::Cli, fp).await.unwrap();
    assert!(init.pairing_code.starts_with("TK-"));

    let creds = pairing.wait_for_approval(&init).await.unwrap();
    assert!(is_valid_canonical_device_id(&creds.device_id));
    assert!(is_valid_work_order_id(&creds.work_order_id));

    // Ponovno preuzimanje tokena mora vratiti grešku (HTTP 410 Gone)
    let second = pairing.poll_status(&init.poll_id).await;
    assert!(second.is_err());

    // Debug ne sme da otkrije session_token
    let dbg = format!("{creds:?}");
    assert!(!dbg.contains(creds.token_str()));
    assert!(dbg.contains("<REDACTED>"));

    hub.shutdown();
}

#[tokio::test]
async fn sec03_scope_violation_rejects_other_session_token() {
    let hub = start_mock_hub(
        "127.0.0.1:0".parse().unwrap(),
        MockHubOptions::default(),
    )
    .await;

    hub.state
        .register_external_session("ses_other", "dev_111111111111", "tok_other")
        .await;

    let http = reqwest::Client::new();
    let pairing = PairingClient::new(http.clone(), &hub.base_url, Channel::Staging);
    let init = pairing
        .init_pairing(ClientMode::Cli, collect_hardware_fingerprint(&[]))
        .await
        .unwrap();
    let creds = pairing.wait_for_approval(&init).await.unwrap();

    // Pokušaj pristupa tuđoj sesiji sa validnim tokenom za drugu sesiju -> 403
    let resp = http
        .post(format!("{}/api/v2/sessions/ses_other/switch-technician", hub.base_url))
        .header("X-Environment", "staging")
        .header("Authorization", format!("Bearer {}", creds.token_str()))
        .json(&serde_json::json!({"reason": "neovlašćen pristup"}))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 403);

    hub.shutdown();
}

#[tokio::test]
async fn full_ws_flow_queue_failover_sync_tool_checkpoint_and_switch_technician() {
    let hub = start_mock_hub(
        "127.0.0.1:0".parse().unwrap(),
        MockHubOptions {
            environment: Channel::Staging,
            auto_approve: true,
            approve_delay_ms: 10,
        },
    )
    .await;

    let http = reqwest::Client::new();
    let pairing = PairingClient::new(http, &hub.base_url, Channel::Staging);
    let init = pairing
        .init_pairing(ClientMode::Cli, collect_hardware_fingerprint(&[]))
        .await
        .unwrap();
    let creds = pairing.wait_for_approval(&init).await.unwrap();
    let session_id = creds.session_id.clone();

    let creds_arc = Arc::new(Mutex::new(creds));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();

    let ws_task = tokio::spawn(run_ws_session(
        creds_arc.clone(),
        Channel::Staging,
        ToolExecutor::new(vec![]),
        WsClientOptions {
            heartbeat_interval: Duration::from_secs(10),
            reconnect_backoff: Duration::from_millis(100),
            max_reconnect_attempts: 5,
        },
        cmd_rx,
        ui_tx,
    ));

    recv_until(&mut ui_rx, Duration::from_secs(3), |e| {
        matches!(e, SessionUiEvent::SessionReady { .. })
    })
    .await;

    // 1. Standardni potez: queue_status -> failover -> sync tool -> checkpoint (source: agy_v2)
    cmd_tx
        .send(ClientCommand::SendUserMessage("Proveri disk".to_string()))
        .unwrap();

    let mut saw_queue = false;
    let mut saw_failover = false;
    let mut saw_checkpoint = false;
    timeout(Duration::from_secs(5), async {
        while let Some(ev) = ui_rx.recv().await {
            match ev {
                SessionUiEvent::QueueStatus { position, .. } => {
                    assert_eq!(position, 2);
                    saw_queue = true;
                }
                SessionUiEvent::SlotFailover { .. } => saw_failover = true,
                SessionUiEvent::CheckpointSaved {
                    source,
                    work_order_id,
                    ..
                } => {
                    assert_eq!(source, "agy_v2");
                    assert!(is_valid_work_order_id(&work_order_id));
                    saw_checkpoint = true;
                }
                SessionUiEvent::AssistantDone { .. } if saw_checkpoint => break,
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert!(saw_queue && saw_failover && saw_checkpoint);

    // 2. Async job (system_integrity) sa tool_progress
    cmd_tx
        .send(ClientCommand::SendUserMessage("Pokreni async proveru".to_string()))
        .unwrap();
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::ToolProgress { .. })
    })
    .await;
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::ToolFinished { tool_name, .. } if tool_name == "system_integrity")
    })
    .await;
    assert!(!hub.state.received_progress(&session_id).await.is_empty());

    // 3. Hard-block destruktivne komande (SEC-05)
    cmd_tx
        .send(ClientCommand::SendUserMessage("approve_danger".to_string()))
        .unwrap();
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::CommandAutoBlocked { .. })
    })
    .await;
    // Sačekaj server potvrdu (CheckpointSaved) da bi WS ToolResult sigurno stigao na hub.
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::CheckpointSaved { summary, .. } if summary.contains("tc_danger_1"))
    })
    .await;
    let results = hub.state.received_tool_results(&session_id).await;
    assert!(
        results
            .iter()
            .any(|(id, st)| id == "tc_danger_1" && *st == ToolResultStatus::Blocked)
    );

    // 4. Bezbedna komanda zahteva odobrenje i izvršava se tek posle Approved
    cmd_tx
        .send(ClientCommand::SendUserMessage("approve_safe".to_string()))
        .unwrap();
    let appr_id = match recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::ApprovalRequired { .. })
    })
    .await
    {
        SessionUiEvent::ApprovalRequired { approval_id, .. } => approval_id,
        _ => unreachable!(),
    };
    cmd_tx
        .send(ClientCommand::RespondApproval {
            approval_id: appr_id,
            decision: ApprovalDecision::Approved,
        })
        .unwrap();
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::ToolFinished { tool_name, status, .. } if tool_name == "run_command" && *status == ToolResultStatus::Completed)
    })
    .await;

    // 5. Switch Technician handoff
    let handoff = {
        let guard = creds_arc.lock().await;
        pairing
            .request_switch_technician(&guard, "Smena")
            .await
            .unwrap()
    };
    assert!(
        hub.state
            .approve_handoff(&handoff.handoff_id, "Jelena Jovanović")
            .await
    );
    recv_until(&mut ui_rx, Duration::from_secs(5), |e| {
        matches!(e, SessionUiEvent::TechnicianSwitched { technician_display_name, .. } if technician_display_name == "Jelena Jovanović")
    })
    .await;

    cmd_tx.send(ClientCommand::Shutdown).unwrap();
    let _ = ws_task.await;
    hub.shutdown();
}

#[tokio::test]
async fn res01_reconnect_resumes_from_last_seq_and_keeps_tool_idempotent() {
    let hub = start_mock_hub(
        "127.0.0.1:0".parse().unwrap(),
        MockHubOptions {
            environment: Channel::Staging,
            auto_approve: true,
            approve_delay_ms: 10,
        },
    )
    .await;

    let http = reqwest::Client::new();
    let pairing = PairingClient::new(http, &hub.base_url, Channel::Staging);
    let init = pairing
        .init_pairing(ClientMode::Cli, collect_hardware_fingerprint(&[]))
        .await
        .unwrap();
    let creds = pairing.wait_for_approval(&init).await.unwrap();
    let session_id = creds.session_id.clone();

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();

    let ws_task = tokio::spawn(run_ws_session(
        Arc::new(Mutex::new(creds)),
        Channel::Staging,
        ToolExecutor::new(vec![]),
        WsClientOptions {
            heartbeat_interval: Duration::from_secs(10),
            reconnect_backoff: Duration::from_millis(80),
            max_reconnect_attempts: 5,
        },
        cmd_rx,
        ui_tx,
    ));

    recv_until(&mut ui_rx, Duration::from_secs(3), |e| {
        matches!(e, SessionUiEvent::SessionReady { .. })
    })
    .await;

    // Trigger simuliranog prekida mreže usred poteza
    cmd_tx
        .send(ClientCommand::SendUserMessage("drop".to_string()))
        .unwrap();

    let mut reconnected = false;
    let mut saw_replayed_msg = false;
    timeout(Duration::from_secs(5), async {
        while let Some(ev) = ui_rx.recv().await {
            match ev {
                SessionUiEvent::Connected { reconnected: true } => reconnected = true,
                SessionUiEvent::AssistantDelta { text, .. }
                    if text.contains("Nastavljeno posle prekida") =>
                {
                    saw_replayed_msg = true;
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .unwrap();

    assert!(reconnected);
    assert!(saw_replayed_msg);
    assert_eq!(
        hub.state
            .tool_dispatch_count(&session_id, "tc_drop_disk_1")
            .await,
        1
    );

    cmd_tx.send(ClientCommand::Shutdown).unwrap();
    let _ = ws_task.await;
    hub.shutdown();
}
