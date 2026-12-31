use std::path::PathBuf;

use egui::{Color32, RichText, ScrollArea};
use serviser_core::config::Channel;
use serviser_core::protocol::ApprovalDecision;
use tokio::sync::mpsc;

use crate::backend::UiAction;
use crate::state::{AppPhase, BackendEvent, GuiState, GuiTab};

pub struct ServiserGuiApp {
    state: GuiState,
    action_tx: mpsc::UnboundedSender<UiAction>,
    ev_rx: mpsc::UnboundedReceiver<BackendEvent>,
}

impl ServiserGuiApp {
    pub fn new(
        state: GuiState,
        action_tx: mpsc::UnboundedSender<UiAction>,
        ev_rx: mpsc::UnboundedReceiver<BackendEvent>,
    ) -> Self {
        Self {
            state,
            action_tx,
            ev_rx,
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.ev_rx.try_recv() {
            self.state.apply_backend_event(ev);
        }
    }
}

impl eframe::App for ServiserGuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events();

        ctx.set_visuals(egui::Visuals::dark());

        // Gornja statusna traka
        egui::TopBottomPanel::top("top_status_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let ch_color = match self.state.channel {
                    Channel::Staging => Color32::from_rgb(218, 112, 214),
                    Channel::Production => Color32::from_rgb(80, 200, 120),
                };
                ui.label(
                    RichText::new(format!("[{}]", self.state.channel.label()))
                        .strong()
                        .color(ch_color),
                );
                ui.separator();
                ui.label(RichText::new(&self.state.device_display).strong());
                if !self.state.work_order_id.is_empty() {
                    ui.separator();
                    ui.label(format!("Nalog: {}", self.state.work_order_id));
                }
                ui.separator();
                ui.label(
                    RichText::new(format!("Serviser: {}", self.state.technician))
                        .color(Color32::LIGHT_BLUE),
                );
                if matches!(self.state.phase, AppPhase::ActiveSession)
                    && ui.button("Promeni servisera").clicked()
                {
                    let _ = self.action_tx.send(UiAction::RequestSwitchTechnician);
                }
                ui.separator();
                ui.label(format!("Veza: {}", self.state.conn_status));
                ui.separator();
                ui.label(format!("AI Slot: {}", self.state.queue_info));
            });
        });

        // Levi bočni panel: TK-002 hardverski otisak
        egui::SidePanel::left("hardware_panel")
            .resizable(true)
            .default_width(270.0)
            .show(ctx, |ui| {
                ui.heading("Hardverski profil (TK-002)");
                ui.separator();
                ScrollArea::vertical().show(ui, |ui| {
                    let fp = &self.state.fingerprint;
                    ui.label(RichText::new("Proizvođač / Model").strong());
                    ui.label(format!("{} {}", fp.manufacturer, fp.model));
                    ui.add_space(4.0);

                    ui.label(RichText::new("Serijski broj").strong());
                    let sn = if fp.serial_number.is_empty() {
                        "(prazno)"
                    } else {
                        &fp.serial_number
                    };
                    if fp.is_generic_serial {
                        ui.label(
                            RichText::new(format!("{sn} [GENERIČKI]"))
                                .color(Color32::from_rgb(255, 190, 60)),
                        );
                    } else {
                        ui.label(sn);
                    }
                    ui.add_space(4.0);

                    if !self.state.device_id.is_empty() {
                        ui.label(RichText::new("Kanonski ID").strong());
                        ui.label(&self.state.device_id);
                        ui.add_space(4.0);
                    }

                    ui.label(RichText::new("CPU / RAM").strong());
                    ui.label(format!("{} | {:.1} GB", fp.cpu, fp.ram_gb));
                    ui.add_space(4.0);

                    ui.label(RichText::new("OS").strong());
                    ui.label(&fp.os_version);
                    ui.add_space(4.0);

                    if let Some(uuid) = &fp.smbios_uuid {
                        ui.label(RichText::new("SMBIOS UUID").strong());
                        ui.label(uuid);
                        ui.add_space(4.0);
                    }
                    if let Some(bb) = &fp.baseboard_product {
                        ui.label(RichText::new("Matična ploča").strong());
                        let sn_part = fp.baseboard_serial.as_deref().unwrap_or("-");
                        ui.label(format!("{bb} (SN: {sn_part})"));
                        ui.add_space(4.0);
                    }
                    if let Some(bios) = &fp.bios_version {
                        ui.label(RichText::new("BIOS").strong());
                        ui.label(bios);
                        ui.add_space(4.0);
                    }
                    if let Some(gpu) = &fp.gpu {
                        ui.label(RichText::new("GPU").strong());
                        ui.label(gpu);
                        ui.add_space(4.0);
                    }
                    if let Some(bat) = &fp.battery {
                        ui.label(RichText::new("Baterija").strong());
                        ui.label(bat);
                        ui.add_space(4.0);
                    }

                    ui.label(RichText::new("Diskovi (bez SN u otisku)").strong());
                    if fp.disks.is_empty() {
                        ui.label("-");
                    } else {
                        for d in &fp.disks {
                            ui.label(format!("• {} ({}, {} GB)", d.model, d.bus, d.size_gb));
                        }
                    }
                    ui.add_space(4.0);

                    ui.label(RichText::new("Fizičke MAC adrese").strong());
                    if fp.mac_addresses.is_empty() {
                        ui.label("-");
                    } else {
                        for mac in &fp.mac_addresses {
                            ui.label(format!("• {mac}"));
                        }
                    }

                    if !self.state.async_status.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(&self.state.async_status)
                                .color(Color32::from_rgb(255, 210, 90)),
                        );
                        if ui.button("Otkaži aktivni zadatak").clicked() {
                            let _ = self.action_tx.send(UiAction::CancelTurn {
                                turn_id: self.state.active_turn_id.clone(),
                                tool_call_id: self.state.active_async_tool_id.clone(),
                            });
                        }
                    }
                });
            });

        // Centralni panel po fazi
        egui::CentralPanel::default().show(ctx, |ui| match &mut self.state.phase {
            AppPhase::Connecting(status_msg) => {
                let msg = status_msg.clone();
                ui.vertical_centered(|ui| {
                    ui.add_space(80.0);
                    ui.heading("AGY Serviser v2 (Read-Only Zero-Secret)");
                    ui.add_space(12.0);
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label(msg);
                    ui.add_space(20.0);
                    if ui.button("Pokreni Offline dijagnostiku").clicked() {
                        self.state.begin_offline("offline_izvestaj.md".to_string());
                        let _ = self.action_tx.send(UiAction::StartOffline);
                    }
                });
            }
            AppPhase::Error(err_msg) => {
                let msg = err_msg.clone();
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.heading(
                        RichText::new("Povezivanje nije uspelo")
                            .color(Color32::from_rgb(240, 100, 100)),
                    );
                    ui.add_space(10.0);
                    ui.label(msg);
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if ui.button("Pokušaj ponovo").clicked() {
                            self.state.phase =
                                AppPhase::Connecting("Ponovno povezivanje...".to_string());
                            let _ = self.action_tx.send(UiAction::StartOnline);
                        }
                        if ui.button("Pokreni Offline dijagnostiku").clicked() {
                            self.state.begin_offline("offline_izvestaj.md".to_string());
                            let _ = self.action_tx.send(UiAction::StartOffline);
                        }
                    });
                });
            }
            AppPhase::Pairing {
                code,
                expires_at,
                hint,
                hub_url,
            } => {
                let code_str = code.clone();
                let exp_str = expires_at.format("%H:%M:%S UTC").to_string();
                let hub_str = hub_url.clone();
                let hint_clone = hint.clone();
                ui.vertical_centered(|ui| {
                    ui.add_space(60.0);
                    ui.heading("Uparivanje sa ServiceHub-om");
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(&code_str)
                            .size(44.0)
                            .strong()
                            .color(Color32::from_rgb(80, 220, 140)),
                    );
                    ui.add_space(12.0);
                    ui.label("Odobrite ovaj kod na svom nalogu u ServiceHub web aplikaciji.");
                    ui.label(format!("Server: {hub_str} | Ističe: {exp_str}"));
                    if let Some(h) = hint_clone {
                        if h.is_known_device {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!(
                                    "Uređaj je već evidentiran (aktivnih sesija: {}).",
                                    h.active_sessions_count
                                ))
                                .color(Color32::LIGHT_BLUE),
                            );
                        }
                    }
                    ui.add_space(20.0);
                    ui.spinner();
                    ui.add_space(16.0);
                    if ui.button("Prebaci u Offline mod").clicked() {
                        self.state.begin_offline("offline_izvestaj.md".to_string());
                        let _ = self.action_tx.send(UiAction::StartOffline);
                    }
                });
            }
            AppPhase::ActiveSession => {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.state.active_tab,
                        GuiTab::Chat,
                        "Dijagnostički Chat",
                    );
                    ui.selectable_value(
                        &mut self.state.active_tab,
                        GuiTab::ToolsAndCheckpoints,
                        format!(
                            "Nalazi i Alati ({}/{})",
                            self.state.tool_runs.len(),
                            self.state.checkpoints.len()
                        ),
                    );
                });
                ui.separator();

                match self.state.active_tab {
                    GuiTab::Chat => {
                        let avail_h = ui.available_height() - 48.0;
                        ScrollArea::vertical()
                            .max_height(avail_h.max(120.0))
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                for entry in &self.state.messages {
                                    let role_color = match entry.role.as_str() {
                                        "SERVISER" => Color32::from_rgb(255, 210, 90),
                                        "AI" => Color32::from_rgb(100, 220, 255),
                                        "ALAT" => Color32::from_rgb(140, 175, 255),
                                        "CHECKPOINT" => Color32::from_rgb(80, 220, 140),
                                        "BLOKIRANO" | "GREŠKA" => {
                                            Color32::from_rgb(245, 100, 100)
                                        }
                                        _ => Color32::GRAY,
                                    };
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(format!("[{}]", entry.role))
                                                .strong()
                                                .color(role_color),
                                        );
                                        ui.label(&entry.text);
                                    });
                                    ui.add_space(4.0);
                                }
                                if !self.state.streaming_buffer.is_empty() {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new("[AI]")
                                                .strong()
                                                .color(Color32::from_rgb(100, 220, 255)),
                                        );
                                        ui.label(&self.state.streaming_buffer);
                                    });
                                }
                            });

                        ui.separator();
                        ui.horizontal(|ui| {
                            let te = ui.add(
                                egui::TextEdit::singleline(&mut self.state.input)
                                    .desired_width(ui.available_width() - 160.0)
                                    .hint_text("Opišite simptom ili pošaljite pitanje..."),
                            );
                            let send_clicked = ui.button("Pošalji").clicked();
                            let enter_pressed =
                                te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            if (send_clicked || enter_pressed) && !self.state.input.trim().is_empty()
                            {
                                let text = self.state.input.trim().to_string();
                                self.state.input.clear();
                                self.state.push_message("SERVISER", text.clone());
                                let _ = self.action_tx.send(UiAction::SendMessage(text));
                                te.request_focus();
                            }
                            if ui.button("Otkaži").clicked() {
                                let _ = self.action_tx.send(UiAction::CancelTurn {
                                    turn_id: self.state.active_turn_id.clone(),
                                    tool_call_id: self.state.active_async_tool_id.clone(),
                                });
                            }
                        });
                    }
                    GuiTab::ToolsAndCheckpoints => {
                        ScrollArea::vertical().show(ui, |ui| {
                            ui.heading("Izvršeni alati");
                            egui::Grid::new("tools_grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.strong("Alat");
                                    ui.strong("Mod");
                                    ui.strong("Status");
                                    ui.strong("Detalj");
                                    ui.end_row();
                                    for r in &self.state.tool_runs {
                                        ui.label(&r.tool_name);
                                        ui.label(format!("{:?}", r.mode));
                                        ui.label(&r.status);
                                        ui.label(&r.detail);
                                        ui.end_row();
                                    }
                                });

                            ui.add_space(16.0);
                            ui.heading("Checkpointi i TK-002 Faults");
                            egui::Grid::new("checkpoints_grid")
                                .striped(true)
                                .show(ui, |ui| {
                                    ui.strong("Fault ID");
                                    ui.strong("Nalog");
                                    ui.strong("Izvor");
                                    ui.strong("Status");
                                    ui.strong("Sažetak");
                                    ui.end_row();
                                    for c in &self.state.checkpoints {
                                        ui.label(&c.fault_id);
                                        ui.label(&c.work_order_id);
                                        ui.label(&c.source);
                                        ui.label(&c.device_status);
                                        ui.label(&c.summary);
                                        ui.end_row();
                                    }
                                });
                        });
                    }
                }
            }
            AppPhase::Offline {
                running,
                report,
                export_path,
                export_status,
            } => {
                ui.heading("Offline Dijagnostika (bez LAN / AI)");
                ui.separator();
                if *running {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Pokretanje lokalnih read-only alata...");
                    });
                } else if let Some(rep) = report.clone() {
                    ui.horizontal(|ui| {
                        ui.label("Putanja za export:");
                        ui.text_edit_singleline(export_path);
                        if ui.button("Sačuvaj izveštaj").clicked() {
                            let dest = PathBuf::from(export_path.trim());
                            let _ = self
                                .action_tx
                                .send(UiAction::ExportOffline { report: rep.clone(), dest });
                        }
                    });
                    if let Some(st) = export_status {
                        ui.label(RichText::new(st.as_str()).color(Color32::from_rgb(80, 220, 140)));
                    }
                    ui.separator();
                    ScrollArea::vertical().show(ui, |ui| {
                        ui.monospace(&rep.markdown);
                    });
                }
            }
        });

        // Modal za odobrenje rizične komande (SEC-05)
        if let Some(modal) = self.state.approval_modal.clone() {
            egui::Window::new("Bezbednosna potvrda komande")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        RichText::new(format!("Nivo rizika: {}", modal.risk_level))
                            .strong()
                            .color(Color32::from_rgb(255, 200, 70)),
                    );
                    ui.label(format!("Shell: {} | Call ID: {}", modal.shell, modal.tool_call_id));
                    ui.add_space(4.0);
                    ui.monospace(&modal.command);
                    ui.add_space(6.0);
                    ui.label(format!("Objašnjenje: {}", modal.explanation));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Odobri i izvrši").clicked() {
                            let _ = self.action_tx.send(UiAction::RespondApproval {
                                approval_id: modal.approval_id.clone(),
                                decision: ApprovalDecision::Approved,
                            });
                            self.state.approval_modal = None;
                        }
                        if ui.button("Odbij").clicked() {
                            let _ = self.action_tx.send(UiAction::RespondApproval {
                                approval_id: modal.approval_id,
                                decision: ApprovalDecision::Rejected,
                            });
                            self.state.approval_modal = None;
                        }
                    });
                });
        }

        // Modal za promenu servisera (Switch Technician)
        if let Some(code) = self.state.switch_modal.clone() {
            egui::Window::new("Primopredaja sesije (Switch Technician)")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label("Novi serviser treba da odobri kod u ServiceHub aplikaciji:");
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(&code)
                            .size(30.0)
                            .strong()
                            .color(Color32::from_rgb(80, 220, 140)),
                    );
                    ui.add_space(8.0);
                    if ui.button("Zatvori").clicked() {
                        self.state.switch_modal = None;
                    }
                });
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = self.action_tx.send(UiAction::Shutdown);
    }
}
