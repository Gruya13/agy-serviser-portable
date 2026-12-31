use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serviser_core::config::{Channel, ChannelConfig};
use serviser_core::discovery::resolve_hub_url;
use serviser_core::health::check_health_fail_closed;
use serviser_core::offline::{OfflineReport, run_offline_diagnostics, write_offline_export};
use serviser_core::pairing::{PairingClient, SessionCredentials};
use serviser_core::protocol::{ApprovalDecision, ClientMode, HardwareFingerprint};
use serviser_core::tools::ToolExecutor;
use serviser_core::ws_client::{ClientCommand, WsClientOptions, run_ws_session};
use tokio::sync::{Mutex, mpsc};

use crate::state::BackendEvent;

#[derive(Debug, Clone)]
pub enum UiAction {
    StartOnline,
    StartOffline,
    ExportOffline {
        report: OfflineReport,
        dest: PathBuf,
    },
    SendMessage(String),
    RespondApproval {
        approval_id: String,
        decision: ApprovalDecision,
    },
    CancelTurn {
        turn_id: Option<String>,
        tool_call_id: Option<String>,
    },
    RequestSwitchTechnician,
    Shutdown,
}

#[derive(Clone)]
pub struct BackendConfig {
    pub channel: Channel,
    pub channel_cfg: ChannelConfig,
    pub explicit_hub_url: Option<String>,
    pub auto_discovery: bool,
    pub shared_macs: Vec<String>,
    pub fingerprint: HardwareFingerprint,
}

/// Pokreće pozadinsku Tokio nit nezavisnu od `egui` render petlje.
pub fn spawn_backend(
    cfg: BackendConfig,
    egui_ctx: egui::Context,
) -> (
    mpsc::UnboundedSender<UiAction>,
    mpsc::UnboundedReceiver<BackendEvent>,
) {
    let (action_tx, mut action_rx) = mpsc::unbounded_channel::<UiAction>();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel::<BackendEvent>();

    std::thread::Builder::new()
        .name("serviser-gui-backend".to_string())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");

            rt.block_on(async move {
                let emit = |event: BackendEvent| {
                    let _ = ev_tx.send(event);
                    egui_ctx.request_repaint();
                };

                let mut active_ws_cmd: Option<mpsc::UnboundedSender<ClientCommand>> = None;
                let mut active_pairing: Option<PairingClient> = None;
                let mut active_creds: Option<Arc<Mutex<SessionCredentials>>> = None;

                while let Some(action) = action_rx.recv().await {
                    match action {
                        UiAction::StartOffline => {
                            let report = run_offline_diagnostics(&cfg.shared_macs).await;
                            emit(BackendEvent::OfflineFinished(report));
                        }
                        UiAction::ExportOffline { report, dest } => {
                            let res = write_offline_export(&report, &dest)
                                .map(|()| dest.display().to_string())
                                .map_err(|e| e.to_string());
                            emit(BackendEvent::OfflineExported(res));
                        }
                        UiAction::StartOnline => {
                            if let Some(tx) = active_ws_cmd.take() {
                                let _ = tx.send(ClientCommand::Shutdown);
                            }
                            active_pairing = None;
                            active_creds = None;

                            emit(BackendEvent::StatusUpdate(
                                "Traženje ServiceHub servera na radioničkom LAN-u...".to_string(),
                            ));

                            let (hub_url, source) = resolve_hub_url(
                                cfg.explicit_hub_url.as_deref(),
                                cfg.auto_discovery,
                                cfg.channel,
                                &cfg.channel_cfg,
                            )
                            .await;

                            let http = match reqwest::Client::builder()
                                .timeout(Duration::from_secs(10))
                                .build()
                            {
                                Ok(c) => c,
                                Err(e) => {
                                    emit(BackendEvent::FatalError(format!(
                                        "Neuspešna inicijalizacija HTTP klijenta: {e}"
                                    )));
                                    continue;
                                }
                            };

                            emit(BackendEvent::StatusUpdate(format!(
                                "Fail-closed provera kanala '{}' na {}...",
                                cfg.channel, hub_url
                            )));

                            let health = match check_health_fail_closed(
                                &http,
                                &hub_url,
                                cfg.channel,
                            )
                            .await
                            {
                                Ok(h) => h,
                                Err(e) => {
                                    emit(BackendEvent::FatalError(e.to_string()));
                                    continue;
                                }
                            };

                            emit(BackendEvent::HubReady {
                                hub_url: hub_url.clone(),
                                source: source.to_string(),
                                env: health.environment.clone(),
                                ai_pool_status: health.ai_pool_status.clone(),
                            });

                            let pairing = PairingClient::new(http, &hub_url, cfg.channel);
                            let init = match pairing
                                .init_pairing(ClientMode::Gui, cfg.fingerprint.clone())
                                .await
                            {
                                Ok(i) => i,
                                Err(e) => {
                                    emit(BackendEvent::FatalError(format!(
                                        "Pairing init neuspešan: {e}"
                                    )));
                                    continue;
                                }
                            };

                            emit(BackendEvent::PairingStarted {
                                code: init.pairing_code.clone(),
                                expires_at: init.expires_at,
                                hint: init.matched_device_hint.clone(),
                                hub_url: hub_url.clone(),
                            });

                            let creds = match pairing.wait_for_approval(&init).await {
                                Ok(c) => c,
                                Err(e) => {
                                    emit(BackendEvent::FatalError(e.to_string()));
                                    continue;
                                }
                            };

                            emit(BackendEvent::SessionEstablished {
                                session_id: creds.session_id.clone(),
                                device_id: creds.device_id.clone(),
                                work_order_id: creds.work_order_id.clone(),
                                device_display_name: creds.device_display_name.clone(),
                                technician_display_name: creds.technician_display_name.clone(),
                                previous_interventions_count: creds.previous_interventions_count,
                            });

                            let creds_arc = Arc::new(Mutex::new(creds));
                            let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
                            let (ui_tx, mut ui_rx) = mpsc::unbounded_channel();

                            let ev_tx_fwd = ev_tx.clone();
                            let ctx_fwd = egui_ctx.clone();
                            tokio::spawn(async move {
                                while let Some(ws_ev) = ui_rx.recv().await {
                                    let _ = ev_tx_fwd.send(BackendEvent::WsEvent(ws_ev));
                                    ctx_fwd.request_repaint();
                                }
                            });

                            let creds_ws = creds_arc.clone();
                            let channel_ws = cfg.channel;
                            let shared_macs = cfg.shared_macs.clone();
                            tokio::spawn(async move {
                                let _ = run_ws_session(
                                    creds_ws,
                                    channel_ws,
                                    ToolExecutor::new(shared_macs),
                                    WsClientOptions::default(),
                                    cmd_rx,
                                    ui_tx,
                                )
                                .await;
                            });

                            active_ws_cmd = Some(cmd_tx);
                            active_pairing = Some(pairing);
                            active_creds = Some(creds_arc);
                        }
                        UiAction::SendMessage(text) => {
                            if let Some(tx) = &active_ws_cmd {
                                let _ = tx.send(ClientCommand::SendUserMessage(text));
                            }
                        }
                        UiAction::RespondApproval {
                            approval_id,
                            decision,
                        } => {
                            if let Some(tx) = &active_ws_cmd {
                                let _ = tx.send(ClientCommand::RespondApproval {
                                    approval_id,
                                    decision,
                                });
                            }
                        }
                        UiAction::CancelTurn {
                            turn_id,
                            tool_call_id,
                        } => {
                            if let Some(tx) = &active_ws_cmd {
                                let _ = tx.send(ClientCommand::CancelTurn {
                                    turn_id,
                                    tool_call_id,
                                });
                            }
                        }
                        UiAction::RequestSwitchTechnician => {
                            if let (Some(pairing), Some(creds)) = (&active_pairing, &active_creds) {
                                let guard = creds.lock().await;
                                match pairing
                                    .request_switch_technician(&guard, "Primopredaja iz GUI")
                                    .await
                                {
                                    Ok(sw) => {
                                        emit(BackendEvent::SwitchCodeReady {
                                            pairing_code: sw.pairing_code,
                                        });
                                    }
                                    Err(e) => {
                                        emit(BackendEvent::FatalError(format!(
                                            "Switch Technician neuspešan: {e}"
                                        )));
                                    }
                                }
                            }
                        }
                        UiAction::Shutdown => {
                            if let Some(tx) = active_ws_cmd.take() {
                                let _ = tx.send(ClientCommand::Shutdown);
                            }
                            break;
                        }
                    }
                }
            });
        })
        .expect("spawn backend thread");

    (action_tx, ev_rx)
}
