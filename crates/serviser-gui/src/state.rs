use chrono::{DateTime, Utc};
use serviser_core::config::Channel;
use serviser_core::offline::OfflineReport;
use serviser_core::protocol::{
    ExecutionMode, HardwareFingerprint, MatchedDeviceHint, ToolResultStatus,
};
use serviser_core::ws_client::SessionUiEvent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiTab {
    Chat,
    ToolsAndCheckpoints,
}

#[derive(Debug, Clone)]
pub enum AppPhase {
    Connecting(String),
    Pairing {
        code: String,
        expires_at: DateTime<Utc>,
        hint: Option<MatchedDeviceHint>,
        hub_url: String,
    },
    ActiveSession,
    Offline {
        running: bool,
        report: Option<OfflineReport>,
        export_path: String,
        export_status: Option<String>,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct ChatEntry {
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ToolRunEntry {
    pub tool_call_id: String,
    pub tool_name: String,
    pub mode: ExecutionMode,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct CheckpointEntry {
    pub fault_id: String,
    pub work_order_id: String,
    pub source: String,
    pub device_status: String,
    pub summary: String,
}

#[derive(Debug, Clone)]
pub struct PendingApprovalModal {
    pub approval_id: String,
    pub tool_call_id: String,
    pub shell: String,
    pub command: String,
    pub risk_level: String,
    pub explanation: String,
}

/// Događaji koje pozadinska Tokio nit šalje ka `egui` prikazu.
#[derive(Debug, Clone)]
pub enum BackendEvent {
    StatusUpdate(String),
    HubReady {
        hub_url: String,
        source: String,
        env: String,
        ai_pool_status: String,
    },
    PairingStarted {
        code: String,
        expires_at: DateTime<Utc>,
        hint: Option<MatchedDeviceHint>,
        hub_url: String,
    },
    SessionEstablished {
        session_id: String,
        device_id: String,
        work_order_id: String,
        device_display_name: String,
        technician_display_name: String,
        previous_interventions_count: u32,
    },
    WsEvent(SessionUiEvent),
    SwitchCodeReady {
        pairing_code: String,
    },
    OfflineFinished(OfflineReport),
    OfflineExported(Result<String, String>),
    FatalError(String),
}

pub struct GuiState {
    pub phase: AppPhase,
    pub active_tab: GuiTab,
    pub channel: Channel,
    pub hub_url: String,
    pub hub_source: String,
    pub ai_pool_status: String,
    pub fingerprint: HardwareFingerprint,
    pub session_id: String,
    pub device_id: String,
    pub work_order_id: String,
    pub device_display: String,
    pub technician: String,
    pub conn_status: String,
    pub queue_info: String,
    pub async_status: String,
    pub active_turn_id: Option<String>,
    pub active_async_tool_id: Option<String>,
    pub messages: Vec<ChatEntry>,
    pub streaming_buffer: String,
    pub input: String,
    pub tool_runs: Vec<ToolRunEntry>,
    pub checkpoints: Vec<CheckpointEntry>,
    pub approval_modal: Option<PendingApprovalModal>,
    pub switch_modal: Option<String>,
}

impl GuiState {
    pub fn new(channel: Channel, fingerprint: HardwareFingerprint) -> Self {
        let device_display = format!("{} {}", fingerprint.manufacturer, fingerprint.model);
        Self {
            phase: AppPhase::Connecting("Inicijalizacija Servis AI v2 klijenta...".to_string()),
            active_tab: GuiTab::Chat,
            channel,
            hub_url: String::new(),
            hub_source: String::new(),
            ai_pool_status: String::new(),
            fingerprint,
            session_id: String::new(),
            device_id: String::new(),
            work_order_id: String::new(),
            device_display,
            technician: "-".to_string(),
            conn_status: "Povezivanje".to_string(),
            queue_info: "Slobodan".to_string(),
            async_status: String::new(),
            active_turn_id: None,
            active_async_tool_id: None,
            messages: Vec::new(),
            streaming_buffer: String::new(),
            input: String::new(),
            tool_runs: Vec::new(),
            checkpoints: Vec::new(),
            approval_modal: None,
            switch_modal: None,
        }
    }

    pub fn push_message(&mut self, role: impl Into<String>, text: impl Into<String>) {
        self.messages.push(ChatEntry {
            role: role.into(),
            text: text.into(),
        });
    }

    pub fn begin_offline(&mut self, default_export_path: String) {
        self.phase = AppPhase::Offline {
            running: true,
            report: None,
            export_path: default_export_path,
            export_status: None,
        };
        self.conn_status = "Offline".to_string();
    }

    pub fn apply_backend_event(&mut self, ev: BackendEvent) {
        match ev {
            BackendEvent::StatusUpdate(msg) => {
                if matches!(self.phase, AppPhase::Connecting(_)) {
                    self.phase = AppPhase::Connecting(msg);
                }
            }
            BackendEvent::HubReady {
                hub_url,
                source,
                env,
                ai_pool_status,
            } => {
                self.hub_url = hub_url;
                self.hub_source = source;
                self.ai_pool_status = ai_pool_status;
                self.conn_status = format!("Health OK ({env})");
            }
            BackendEvent::PairingStarted {
                code,
                expires_at,
                hint,
                hub_url,
            } => {
                self.hub_url = hub_url.clone();
                self.conn_status = "Čeka se odobrenje".to_string();
                self.phase = AppPhase::Pairing {
                    code,
                    expires_at,
                    hint,
                    hub_url,
                };
            }
            BackendEvent::SessionEstablished {
                session_id,
                device_id,
                work_order_id,
                device_display_name,
                technician_display_name,
                previous_interventions_count,
            } => {
                self.session_id = session_id.clone();
                self.device_id = device_id.clone();
                self.work_order_id = work_order_id.clone();
                self.device_display = device_display_name;
                self.technician = technician_display_name;
                self.conn_status = "Otvaranje WS...".to_string();
                self.phase = AppPhase::ActiveSession;
                self.push_message(
                    "SISTEM",
                    format!(
                        "Sesija otvorena ({session_id}) | Uređaj: {device_id} | Radni nalog: {work_order_id} | Prethodnih intervencija: {previous_interventions_count}"
                    ),
                );
            }
            BackendEvent::WsEvent(ws_ev) => self.apply_ws_event(ws_ev),
            BackendEvent::SwitchCodeReady { pairing_code } => {
                self.switch_modal = Some(pairing_code);
            }
            BackendEvent::OfflineFinished(report) => {
                if let AppPhase::Offline {
                    running,
                    report: slot,
                    ..
                } = &mut self.phase
                {
                    *running = false;
                    *slot = Some(report);
                } else {
                    self.phase = AppPhase::Offline {
                        running: false,
                        report: Some(report),
                        export_path: "offline_izvestaj.md".to_string(),
                        export_status: None,
                    };
                }
            }
            BackendEvent::OfflineExported(res) => {
                if let AppPhase::Offline { export_status, .. } = &mut self.phase {
                    *export_status = Some(match res {
                        Ok(path) => format!("Izveštaj sačuvan u: {path}"),
                        Err(err) => format!("Greška pri snimanju: {err}"),
                    });
                }
            }
            BackendEvent::FatalError(err) => {
                self.conn_status = "Greška".to_string();
                if matches!(self.phase, AppPhase::ActiveSession) {
                    self.push_message("GREŠKA", err);
                } else {
                    self.phase = AppPhase::Error(err);
                }
            }
        }
    }

    pub fn apply_ws_event(&mut self, ev: SessionUiEvent) {
        match ev {
            SessionUiEvent::Connected { reconnected } => {
                self.conn_status = if reconnected {
                    "Ponovo povezan".to_string()
                } else {
                    "Povezan".to_string()
                };
            }
            SessionUiEvent::Disconnected {
                reason,
                retrying_in_ms,
            } => {
                self.conn_status = format!("Prekid ({retrying_in_ms} ms)");
                self.push_message("SISTEM", format!("Veza prekinuta: {reason}"));
            }
            SessionUiEvent::SessionReady {
                device_id,
                work_order_id,
                technician_display_name,
                replayed_events,
                ..
            } => {
                if !device_id.is_empty() {
                    self.device_id = device_id.clone();
                }
                if !work_order_id.is_empty() {
                    self.work_order_id = work_order_id;
                }
                if !technician_display_name.is_empty() {
                    self.technician = technician_display_name;
                }
                self.conn_status = "Spreman".to_string();
                if replayed_events > 0 {
                    let target = if device_id.is_empty() {
                        &self.device_id
                    } else {
                        &device_id
                    };
                    self.push_message(
                        "SISTEM",
                        format!("Sinhronizovano {replayed_events} propuštenih događaja za {target}."),
                    );
                }
            }
            SessionUiEvent::QueueStatus {
                position,
                estimated_wait_sec,
                ..
            } => {
                let eta = estimated_wait_sec
                    .map(|s| format!(", ~{s}s"))
                    .unwrap_or_default();
                self.queue_info = format!("Red #{position}{eta}");
            }
            SessionUiEvent::TurnStarted { turn_id } => {
                self.active_turn_id = Some(turn_id);
                self.queue_info = "AI generiše...".to_string();
            }
            SessionUiEvent::SlotFailover { message, .. } => {
                self.queue_info = "Failover slot".to_string();
                self.push_message("SISTEM", message);
            }
            SessionUiEvent::AssistantDelta { text, .. } => {
                self.streaming_buffer.push_str(&text);
            }
            SessionUiEvent::AssistantDone { fallback_text, .. } => {
                if !self.streaming_buffer.is_empty() {
                    let msg = std::mem::take(&mut self.streaming_buffer);
                    self.push_message("AI", msg);
                } else if let Some(txt) = fallback_text.filter(|t| !t.is_empty()) {
                    self.push_message("AI", txt);
                }
                self.active_turn_id = None;
                self.queue_info = "Slobodan".to_string();
            }
            SessionUiEvent::ToolStarted {
                tool_call_id,
                tool_name,
                execution_mode,
            } => {
                if matches!(execution_mode, ExecutionMode::AsyncJob) {
                    self.active_async_tool_id = Some(tool_call_id.clone());
                    self.async_status = format!("Async [{tool_name}]: pokrenuto...");
                }
                self.tool_runs.push(ToolRunEntry {
                    tool_call_id,
                    tool_name: tool_name.clone(),
                    mode: execution_mode,
                    status: "U toku".to_string(),
                    detail: "Izvršavanje...".to_string(),
                });
                self.push_message("ALAT", format!("Pokrenuto: {tool_name}"));
            }
            SessionUiEvent::ToolProgress {
                tool_call_id,
                percent,
                line,
            } => {
                let pct = percent.map(|p| format!("{p}% ")).unwrap_or_default();
                self.async_status = format!("Async: {pct}{line}");
                if let Some(run) = self
                    .tool_runs
                    .iter_mut()
                    .find(|r| r.tool_call_id == tool_call_id)
                {
                    run.detail = format!("{pct}{line}");
                }
            }
            SessionUiEvent::ToolFinished {
                tool_call_id,
                tool_name,
                status,
            } => {
                if self.active_async_tool_id.as_deref() == Some(tool_call_id.as_str()) {
                    self.active_async_tool_id = None;
                    self.async_status.clear();
                }
                let label = format_tool_status(status);
                if let Some(run) = self
                    .tool_runs
                    .iter_mut()
                    .find(|r| r.tool_call_id == tool_call_id)
                {
                    run.status = label.to_string();
                    run.detail = "Završeno".to_string();
                } else {
                    self.tool_runs.push(ToolRunEntry {
                        tool_call_id,
                        tool_name: tool_name.clone(),
                        mode: ExecutionMode::Sync,
                        status: label.to_string(),
                        detail: "Završeno".to_string(),
                    });
                }
                self.push_message("ALAT", format!("Završeno: {tool_name} ({label})"));
            }
            SessionUiEvent::ApprovalRequired {
                tool_call_id,
                approval_id,
                shell,
                command,
                risk_level,
                explanation,
                ..
            } => {
                self.approval_modal = Some(PendingApprovalModal {
                    approval_id,
                    tool_call_id,
                    shell,
                    command,
                    risk_level,
                    explanation,
                });
            }
            SessionUiEvent::CommandAutoBlocked {
                tool_call_id,
                command,
                reason,
            } => {
                self.tool_runs.push(ToolRunEntry {
                    tool_call_id,
                    tool_name: "run_command".to_string(),
                    mode: ExecutionMode::Sync,
                    status: "BLOKIRANO".to_string(),
                    detail: format!("{command} — {reason}"),
                });
                self.push_message(
                    "BLOKIRANO",
                    format!("Komanda odbijena politikom: `{command}` ({reason})"),
                );
            }
            SessionUiEvent::CheckpointSaved {
                fault_id,
                work_order_id,
                source,
                device_status,
                summary,
            } => {
                self.checkpoints.push(CheckpointEntry {
                    fault_id: fault_id.clone(),
                    work_order_id,
                    source,
                    device_status: device_status.clone(),
                    summary: summary.clone(),
                });
                self.push_message(
                    "CHECKPOINT",
                    format!("[{device_status}] {summary} (fault: {fault_id})"),
                );
            }
            SessionUiEvent::TechnicianSwitched {
                previous_technician,
                technician_display_name,
            } => {
                self.technician = technician_display_name.clone();
                self.switch_modal = None;
                self.push_message(
                    "SISTEM",
                    format!("Primopredaja sesije: {previous_technician} -> {technician_display_name}"),
                );
            }
            SessionUiEvent::ServerError { code, message, .. } => {
                self.push_message("GREŠKA", format!("[{code}] {message}"));
            }
            SessionUiEvent::SessionEnded { reason } => {
                self.conn_status = "Zatvoreno".to_string();
                self.push_message("SISTEM", reason);
            }
        }
    }
}

fn format_tool_status(status: ToolResultStatus) -> &'static str {
    match status {
        ToolResultStatus::Completed => "OK",
        ToolResultStatus::Failed => "GREŠKA",
        ToolResultStatus::Blocked => "BLOKIRANO",
        ToolResultStatus::Cancelled => "OTKAZANO",
        ToolResultStatus::Timeout => "TIMEOUT",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serviser_core::protocol::DiskFingerprint;

    fn sample_fp() -> HardwareFingerprint {
        HardwareFingerprint {
            manufacturer: "LENOVO".to_string(),
            model: "ThinkPad T14".to_string(),
            device_tag_hint: "LENOVO_ThinkPad_T14_PF3X1234".to_string(),
            serial_number: "PF3X1234".to_string(),
            is_generic_serial: false,
            smbios_uuid: Some("4C4C4544-0047-3710-8058-B8C04F313233".to_string()),
            baseboard_serial: Some("CN08G7X".to_string()),
            baseboard_product: Some("20W0".to_string()),
            bios_version: Some("N34ET59W".to_string()),
            cpu: "i5-1135G7".to_string(),
            ram_gb: 16.0,
            gpu: Some("Iris Xe".to_string()),
            battery: Some("51Wh".to_string()),
            os_version: "Windows 11 Pro".to_string(),
            disks: vec![DiskFingerprint {
                model: "SAMSUNG NVMe".to_string(),
                bus: "NVMe".to_string(),
                size_gb: 512,
            }],
            mac_addresses: vec!["10:20:30:40:50:60".to_string()],
        }
    }

    #[test]
    fn pairing_transitions_to_active_session() {
        let mut st = GuiState::new(Channel::Staging, sample_fp());
        st.apply_backend_event(BackendEvent::PairingStarted {
            code: "TK-4829".to_string(),
            expires_at: Utc::now(),
            hint: Some(MatchedDeviceHint {
                is_known_device: true,
                active_sessions_count: 1,
                ..Default::default()
            }),
            hub_url: "http://127.0.0.1:8081".to_string(),
        });
        assert!(matches!(st.phase, AppPhase::Pairing { ref code, .. } if code == "TK-4829"));

        st.apply_backend_event(BackendEvent::SessionEstablished {
            session_id: "ses_1".to_string(),
            device_id: "dev_a1b2c3d4e5f6".to_string(),
            work_order_id: "WO-2026-0042".to_string(),
            device_display_name: "LENOVO ThinkPad T14 (PF3X1234)".to_string(),
            technician_display_name: "Marko Petrović".to_string(),
            previous_interventions_count: 2,
        });
        assert!(matches!(st.phase, AppPhase::ActiveSession));
        assert_eq!(st.device_id, "dev_a1b2c3d4e5f6");
        assert_eq!(st.work_order_id, "WO-2026-0042");
        assert_eq!(st.technician, "Marko Petrović");
    }

    #[test]
    fn handles_queue_failover_and_streaming() {
        let mut st = GuiState::new(Channel::Production, sample_fp());
        st.apply_ws_event(SessionUiEvent::QueueStatus {
            turn_id: "t1".to_string(),
            state: "queued".to_string(),
            position: 2,
            estimated_wait_sec: Some(10),
        });
        assert!(st.queue_info.contains("#2"));

        st.apply_ws_event(SessionUiEvent::SlotFailover {
            turn_id: "t1".to_string(),
            reason: "quota_cooldown".to_string(),
            message: "Prebačeno na rezervni slot.".to_string(),
        });
        assert_eq!(st.queue_info, "Failover slot");

        st.apply_ws_event(SessionUiEvent::AssistantDelta {
            turn_id: "t1".to_string(),
            text: "Zdravo ".to_string(),
        });
        st.apply_ws_event(SessionUiEvent::AssistantDelta {
            turn_id: "t1".to_string(),
            text: "svete.".to_string(),
        });
        st.apply_ws_event(SessionUiEvent::AssistantDone {
            turn_id: "t1".to_string(),
            message_id: "m1".to_string(),
            fallback_text: Some("Ignorisano jer već postoje delte".to_string()),
        });
        assert!(st.streaming_buffer.is_empty());
        assert_eq!(st.messages.last().unwrap().text, "Zdravo svete.");
        assert_eq!(st.queue_info, "Slobodan");
    }

    #[test]
    fn tracks_async_tool_and_checkpoint_agy_v2() {
        let mut st = GuiState::new(Channel::Staging, sample_fp());
        st.apply_ws_event(SessionUiEvent::ToolStarted {
            tool_call_id: "tc_1".to_string(),
            tool_name: "system_integrity".to_string(),
            execution_mode: ExecutionMode::AsyncJob,
        });
        assert_eq!(st.active_async_tool_id.as_deref(), Some("tc_1"));
        st.apply_ws_event(SessionUiEvent::ToolProgress {
            tool_call_id: "tc_1".to_string(),
            percent: Some(50),
            line: "Provera".to_string(),
        });
        assert!(st.async_status.contains("50%"));
        st.apply_ws_event(SessionUiEvent::ToolFinished {
            tool_call_id: "tc_1".to_string(),
            tool_name: "system_integrity".to_string(),
            status: ToolResultStatus::Completed,
        });
        assert!(st.active_async_tool_id.is_none());
        assert_eq!(st.tool_runs[0].status, "OK");

        st.apply_ws_event(SessionUiEvent::CheckpointSaved {
            fault_id: "flt_1".to_string(),
            work_order_id: "WO-2026-0042".to_string(),
            source: "agy_v2".to_string(),
            device_status: "KVAR_POTVRDJEN".to_string(),
            summary: "SMART greška".to_string(),
        });
        assert_eq!(st.checkpoints.len(), 1);
        assert_eq!(st.checkpoints[0].source, "agy_v2");
    }

    #[test]
    fn handles_approval_modal_and_auto_block() {
        let mut st = GuiState::new(Channel::Staging, sample_fp());
        st.apply_ws_event(SessionUiEvent::ApprovalRequired {
            turn_id: "t1".to_string(),
            tool_call_id: "tc_2".to_string(),
            approval_id: "apr_1".to_string(),
            shell: "powershell".to_string(),
            command: "ipconfig /all".to_string(),
            risk_level: "low".to_string(),
            explanation: "Provera mreže".to_string(),
        });
        assert!(st.approval_modal.is_some());

        st.apply_ws_event(SessionUiEvent::CommandAutoBlocked {
            tool_call_id: "tc_3".to_string(),
            command: "format C:".to_string(),
            reason: "Zabranjeno".to_string(),
        });
        assert_eq!(st.tool_runs.last().unwrap().status, "BLOKIRANO");
    }

    #[test]
    fn handles_switch_technician() {
        let mut st = GuiState::new(Channel::Staging, sample_fp());
        st.apply_backend_event(BackendEvent::SwitchCodeReady {
            pairing_code: "TK-7314".to_string(),
        });
        assert_eq!(st.switch_modal.as_deref(), Some("TK-7314"));

        st.apply_ws_event(SessionUiEvent::TechnicianSwitched {
            previous_technician: "Marko".to_string(),
            technician_display_name: "Jelena".to_string(),
        });
        assert!(st.switch_modal.is_none());
        assert_eq!(st.technician, "Jelena");
    }

    #[test]
    fn handles_offline_report_and_export_status() {
        let mut st = GuiState::new(Channel::Production, sample_fp());
        st.begin_offline("izvestaj.md".to_string());
        st.apply_backend_event(BackendEvent::OfflineFinished(OfflineReport {
            markdown: "# Izvestaj".to_string(),
            device_tag_hint: "LENOVO_T14".to_string(),
        }));
        st.apply_backend_event(BackendEvent::OfflineExported(Ok("izvestaj.md".to_string())));
        match st.phase {
            AppPhase::Offline {
                running,
                report,
                export_status,
                ..
            } => {
                assert!(!running);
                assert!(report.is_some());
                assert!(export_status.unwrap().contains("izvestaj.md"));
            }
            other => panic!("Unexpected phase: {other:?}"),
        }
    }
}
