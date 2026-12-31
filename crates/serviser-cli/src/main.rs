use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use crossterm::event::{Event, EventStream, KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use futures_util::StreamExt;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use serviser_core::config::{Channel, V2Config};
use serviser_core::discovery::resolve_hub_url;
use serviser_core::hardware::collect_hardware_fingerprint;
use serviser_core::health::check_health_fail_closed;
use serviser_core::offline::{run_offline_diagnostics, write_offline_export};
use serviser_core::pairing::{PairingClient, SessionCredentials};
use serviser_core::protocol::{ApprovalDecision, ClientMode};
use serviser_core::tools::ToolExecutor;
use serviser_core::ws_client::{ClientCommand, SessionUiEvent, WsClientOptions, run_ws_session};
use tokio::sync::{Mutex, mpsc};

#[derive(Debug, Parser)]
#[command(
    name = "serviser-cli",
    version,
    about = "AGY Serviser v2 — Zero-Secret Read-Only USB TUI klijent"
)]
struct Args {
    /// ServiceHub kanal ('production' ili 'staging')
    #[arg(long)]
    channel: Option<String>,

    /// Eksplicitni ServiceHub URL (zaobilazi LAN UDP discovery)
    #[arg(long)]
    hub_url: Option<String>,

    /// Putanja do javnog config.toml fajla (Zero-Secret)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Pokretanje u offline modu bez AI / ServiceHub-a
    #[arg(long)]
    offline: bool,

    /// Eksplicitna putanja za snimanje offline Markdown izveštaja
    #[arg(long)]
    export: Option<PathBuf>,

    /// Jednostavan linijski izlaz bez TUI-ja
    #[arg(long)]
    plain: bool,

    /// Proveri LAN UDP discovery, fail-closed health i hardverski otisak bez otvaranja pairinga
    #[arg(long)]
    probe: bool,
}

#[derive(Debug, Clone)]
struct PendingApprovalModal {
    approval_id: String,
    shell: String,
    command: String,
    risk_level: String,
    explanation: String,
}

#[derive(Debug, Clone)]
struct SwitchModal {
    pairing_code: String,
}

struct AppState {
    channel: Channel,
    device_display: String,
    work_order_id: String,
    technician: String,
    conn_status: String,
    queue_info: String,
    async_status: String,
    messages: Vec<(String, String)>,
    input: String,
    streaming_buffer: String,
    active_turn_id: Option<String>,
    active_async_tool_id: Option<String>,
    approval_modal: Option<PendingApprovalModal>,
    switch_modal: Option<SwitchModal>,
    should_quit: bool,
}

impl AppState {
    fn from_creds(channel: Channel, creds: &SessionCredentials) -> Self {
        Self {
            channel,
            device_display: creds.device_display_name.clone(),
            work_order_id: creds.work_order_id.clone(),
            technician: creds.technician_display_name.clone(),
            conn_status: "Povezivanje...".to_string(),
            queue_info: "Slobodan".to_string(),
            async_status: String::new(),
            messages: vec![(
                "SISTEM".to_string(),
                format!(
                    "Sesija otvorena ({}) | Uređaj: {} | Radni nalog: {} | Prethodnih intervencija: {}",
                    creds.session_id,
                    creds.device_id,
                    creds.work_order_id,
                    creds.previous_interventions_count
                ),
            )],
            input: String::new(),
            streaming_buffer: String::new(),
            active_turn_id: None,
            active_async_tool_id: None,
            approval_modal: None,
            switch_modal: None,
            should_quit: false,
        }
    }

    fn apply_event(&mut self, ev: SessionUiEvent) {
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
                self.conn_status = format!("Prekid ({retrying_in_ms} ms): {reason}");
            }
            SessionUiEvent::SessionReady {
                device_id,
                work_order_id,
                technician_display_name,
                replayed_events,
                ..
            } => {
                if !technician_display_name.is_empty() {
                    self.technician = technician_display_name;
                }
                if !work_order_id.is_empty() {
                    self.work_order_id = work_order_id;
                }
                self.conn_status = "Spreman".to_string();
                if replayed_events > 0 {
                    self.messages.push((
                        "SISTEM".to_string(),
                        format!("Sinhronizovano {replayed_events} propuštenih događaja za {device_id}."),
                    ));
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
                self.queue_info = format!("Red čekanja: #{position}{eta}");
            }
            SessionUiEvent::TurnStarted { turn_id } => {
                self.active_turn_id = Some(turn_id);
                self.queue_info = "AI generiše...".to_string();
            }
            SessionUiEvent::SlotFailover { message, .. } => {
                self.queue_info = "Failover slot".to_string();
                self.messages.push(("SISTEM".to_string(), message));
            }
            SessionUiEvent::AssistantDelta { text, .. } => {
                self.streaming_buffer.push_str(&text);
            }
            SessionUiEvent::AssistantDone { fallback_text, .. } => {
                if !self.streaming_buffer.is_empty() {
                    let msg = std::mem::take(&mut self.streaming_buffer);
                    self.messages.push(("AI".to_string(), msg));
                } else if let Some(txt) = fallback_text.filter(|t| !t.is_empty()) {
                    self.messages.push(("AI".to_string(), txt));
                }
                self.active_turn_id = None;
                self.queue_info = "Slobodan".to_string();
            }
            SessionUiEvent::ToolStarted {
                tool_call_id,
                tool_name,
                execution_mode,
            } => {
                if matches!(execution_mode, serviser_core::protocol::ExecutionMode::AsyncJob) {
                    self.active_async_tool_id = Some(tool_call_id);
                    self.async_status = format!("Async [{tool_name}]: pokrenuto...");
                } else {
                    self.messages.push((
                        "ALAT".to_string(),
                        format!("Pokrenuto: {tool_name} ({tool_call_id})"),
                    ));
                }
            }
            SessionUiEvent::ToolProgress { percent, line, .. } => {
                let pct = percent.map(|p| format!("{p}% ")).unwrap_or_default();
                self.async_status = format!("Async: {pct}{line}");
            }
            SessionUiEvent::ToolFinished {
                tool_call_id,
                tool_name,
                status,
            } => {
                if self.active_async_tool_id.as_deref() == Some(tool_call_id.as_str()) {
                    self.active_async_tool_id = None;
                    self.async_status = String::new();
                }
                self.messages.push((
                    "ALAT".to_string(),
                    format!("Završeno: {tool_name} -> {status:?}"),
                ));
            }
            SessionUiEvent::ApprovalRequired {
                approval_id,
                shell,
                command,
                risk_level,
                explanation,
                ..
            } => {
                self.approval_modal = Some(PendingApprovalModal {
                    approval_id,
                    shell,
                    command,
                    risk_level,
                    explanation,
                });
            }
            SessionUiEvent::CommandAutoBlocked {
                command, reason, ..
            } => {
                self.messages.push((
                    "BLOKIRANO".to_string(),
                    format!("Komanda odbijena bezbednosnom politikom: `{command}` ({reason})"),
                ));
            }
            SessionUiEvent::CheckpointSaved {
                fault_id,
                device_status,
                summary,
                ..
            } => {
                self.messages.push((
                    "CHECKPOINT".to_string(),
                    format!("[{device_status}] {summary} (fault: {fault_id})"),
                ));
            }
            SessionUiEvent::TechnicianSwitched {
                previous_technician,
                technician_display_name,
            } => {
                self.technician = technician_display_name.clone();
                self.switch_modal = None;
                self.messages.push((
                    "SISTEM".to_string(),
                    format!("Primopredaja sesije: {previous_technician} -> {technician_display_name}"),
                ));
            }
            SessionUiEvent::ServerError { code, message, .. } => {
                self.messages
                    .push(("GREŠKA".to_string(), format!("[{code}] {message}")));
            }
            SessionUiEvent::SessionEnded { reason } => {
                self.messages.push(("SISTEM".to_string(), reason));
                self.should_quit = true;
            }
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let cfg = V2Config::load_from_path(args.config.as_deref())?;
    let override_ch = match args.channel.as_deref() {
        Some(raw) => Some(raw.parse::<Channel>()?),
        None => None,
    };
    let (channel, ch_cfg) = cfg.active_channel_config(override_ch);

    if args.offline {
        println!("=== AGY Serviser v2 — Offline Dijagnostika (bez LAN/AI) ===");
        let report = run_offline_diagnostics(&cfg.shared_macs).await;
        if let Some(dest) = args.export {
            write_offline_export(&report, &dest)?;
            println!("[OK] Offline izveštaj snimljen u: {}", dest.display());
        } else {
            println!("{}", report.markdown);
            println!("[INFO] Za snimanje izveštaja dodajte --export <putanja.md>.");
        }
        return Ok(());
    }

    let (hub_url, source) = resolve_hub_url(
        args.hub_url.as_deref(),
        cfg.auto_discovery,
        channel,
        &ch_cfg,
    )
    .await;
    println!("[*] Kanal: {} | ServiceHub: {} ({})", channel.label(), hub_url, source);

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()?;

    let health = check_health_fail_closed(&http, &hub_url, channel).await?;
    println!(
        "[OK] ServiceHub v{} dostupan (env={}, AI pool={}).",
        health.protocol_version, health.environment, health.ai_pool_status
    );

    println!("[*] Očitavam TK-002 hardverski otisak u memoriji...");
    let fp = collect_hardware_fingerprint(&cfg.shared_macs);
    println!(
        "    Uređaj: {} {} | SN: {} (generički: {})",
        fp.manufacturer, fp.model, fp.serial_number, fp.is_generic_serial
    );

    if args.probe {
        println!("[OK] Probe uspešan — ServiceHub v2 je dostupan i usklađen sa kanalom '{}'.", channel);
        return Ok(());
    }

    let pairing = PairingClient::new(http, &hub_url, channel);
    let init = pairing.init_pairing(ClientMode::Cli, fp).await?;
    println!("==================================================================");
    println!("  PAIRING KOD:  {}", init.pairing_code);
    println!("  Odobrite zahtev u ServiceHub web aplikaciji (ističe za ~5 min).");
    if let Some(hint) = &init.matched_device_hint {
        if hint.is_known() {
            println!(
                "  [INFO] Uređaj postoji u bazi (aktivnih sesija: {}).",
                hint.active_sessions_count
            );
        }
    }
    println!("==================================================================");

    let creds = pairing.wait_for_approval(&init).await?;
    let initial_state = AppState::from_creds(channel, &creds);
    let creds_arc = Arc::new(Mutex::new(creds));

    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (ui_tx, ui_rx) = mpsc::unbounded_channel();

    let ws_handle = tokio::spawn(run_ws_session(
        creds_arc.clone(),
        channel,
        ToolExecutor::new(cfg.shared_macs),
        WsClientOptions::default(),
        cmd_rx,
        ui_tx,
    ));

    if args.plain {
        run_plain_loop(initial_state, cmd_tx, ui_rx).await?;
    } else {
        run_tui_loop(initial_state, pairing, creds_arc, cmd_tx, ui_rx).await?;
    }

    let _ = ws_handle.await;
    Ok(())
}

async fn run_plain_loop(
    mut app: AppState,
    cmd_tx: mpsc::UnboundedSender<ClientCommand>,
    mut ui_rx: mpsc::UnboundedReceiver<SessionUiEvent>,
) -> Result<()> {
    println!("[*] Plain režim aktivan. Unesite poruku ili /exit.");
    let mut lines = tokio::io::BufReader::new(tokio::io::stdin());
    let mut buf = String::new();

    loop {
        tokio::select! {
            Some(ev) = ui_rx.recv() => {
                match &ev {
                    SessionUiEvent::AssistantDelta { text, .. } => {
                        print!("{text}");
                    }
                    SessionUiEvent::AssistantDone { fallback_text, .. } => {
                        if let Some(txt) = fallback_text {
                            if !txt.is_empty() {
                                println!("\n{txt}");
                                continue;
                            }
                        }
                        println!();
                    }
                    SessionUiEvent::ApprovalRequired { approval_id, command, explanation, .. } => {
                        println!("\n[ODOBRENJE] {command} ({explanation}) -> odbijeno u plain modu (koristite TUI)");
                        let _ = cmd_tx.send(ClientCommand::RespondApproval {
                            approval_id: approval_id.clone(),
                            decision: ApprovalDecision::Rejected,
                        });
                    }
                    _ => {
                        app.apply_event(ev);
                        if let Some((role, msg)) = app.messages.last() {
                            println!("[{role}] {msg}");
                        }
                    }
                }
                if app.should_quit {
                    break;
                }
            }
            res = tokio::io::AsyncBufReadExt::read_line(&mut lines, &mut buf) => {
                if res? == 0 {
                    break;
                }
                let trimmed = buf.trim().to_string();
                buf.clear();
                if trimmed == "/exit" {
                    let _ = cmd_tx.send(ClientCommand::Shutdown);
                    break;
                }
                if !trimmed.is_empty() {
                    let _ = cmd_tx.send(ClientCommand::SendUserMessage(trimmed));
                }
            }
        }
    }
    Ok(())
}

async fn run_tui_loop(
    mut app: AppState,
    pairing: PairingClient,
    creds: Arc<Mutex<SessionCredentials>>,
    cmd_tx: mpsc::UnboundedSender<ClientCommand>,
    mut ui_rx: mpsc::UnboundedReceiver<SessionUiEvent>,
) -> Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut events = EventStream::new();

    let result: Result<()> = loop {
        terminal.draw(|f| draw_ui(f, &app))?;

        if app.should_quit {
            break Ok(());
        }

        tokio::select! {
            Some(ev) = ui_rx.recv() => {
                app.apply_event(ev);
            }
            maybe_term = events.next() => {
                let Some(Ok(term_ev)) = maybe_term else {
                    continue;
                };
                if let Event::Key(key) = term_ev {
                    if let Some(modal) = app.approval_modal.clone() {
                        match key.code {
                            KeyCode::Char('y') | KeyCode::Char('Y') => {
                                let _ = cmd_tx.send(ClientCommand::RespondApproval {
                                    approval_id: modal.approval_id,
                                    decision: ApprovalDecision::Approved,
                                });
                                app.approval_modal = None;
                            }
                            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                                let _ = cmd_tx.send(ClientCommand::RespondApproval {
                                    approval_id: modal.approval_id,
                                    decision: ApprovalDecision::Rejected,
                                });
                                app.approval_modal = None;
                            }
                            _ => {}
                        }
                        continue;
                    }

                    if app.switch_modal.is_some() {
                        if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                            app.switch_modal = None;
                        }
                        continue;
                    }

                    match (key.code, key.modifiers) {
                        (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                            let _ = cmd_tx.send(ClientCommand::CancelTurn {
                                turn_id: app.active_turn_id.clone(),
                                tool_call_id: app.active_async_tool_id.clone(),
                            });
                            app.messages.push(("SISTEM".to_string(), "Poslat zahtev za otkazivanje.".to_string()));
                        }
                        (KeyCode::F(10), _) => {
                            let _ = cmd_tx.send(ClientCommand::Shutdown);
                            app.should_quit = true;
                        }
                        (KeyCode::F(2), _) => {
                            let guard = creds.lock().await;
                            match pairing.request_switch_technician(&guard, "Primopredaja iz CLI TUI").await {
                                Ok(sw) => {
                                    app.switch_modal = Some(SwitchModal { pairing_code: sw.pairing_code });
                                }
                                Err(e) => {
                                    app.messages.push(("GREŠKA".to_string(), format!("Switch Technician neuspešan: {e}")));
                                }
                            }
                        }
                        (KeyCode::Enter, _) => {
                            let text = app.input.trim().to_string();
                            app.input.clear();
                            if text == "/exit" {
                                let _ = cmd_tx.send(ClientCommand::Shutdown);
                                app.should_quit = true;
                            } else if text == "/switch" {
                                let guard = creds.lock().await;
                                match pairing.request_switch_technician(&guard, "Primopredaja (/switch)").await {
                                    Ok(sw) => {
                                        app.switch_modal = Some(SwitchModal { pairing_code: sw.pairing_code });
                                    }
                                    Err(e) => {
                                        app.messages.push(("GREŠKA".to_string(), format!("Switch Technician neuspešan: {e}")));
                                    }
                                }
                            } else if !text.is_empty() {
                                app.messages.push(("SERVISER".to_string(), text.clone()));
                                let _ = cmd_tx.send(ClientCommand::SendUserMessage(text));
                            }
                        }
                        (KeyCode::Backspace, _) => {
                            app.input.pop();
                        }
                        (KeyCode::Char(c), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                            app.input.push(c);
                        }
                        _ => {}
                    }
                }
            }
        }
    };

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

fn draw_ui(f: &mut ratatui::Frame<'_>, app: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(if app.async_status.is_empty() { 0 } else { 2 }),
            Constraint::Length(3),
        ])
        .split(f.area());

    let ch_color = match app.channel {
        Channel::Staging => Color::Magenta,
        Channel::Production => Color::Green,
    };

    let status_line = Line::from(vec![
        Span::styled(
            format!(" [{}] ", app.channel.label()),
            Style::default().fg(ch_color).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("{} | {} | ", app.device_display, app.work_order_id)),
        Span::styled(
            format!("Serviser: {} ", app.technician),
            Style::default().fg(Color::Cyan),
        ),
        Span::raw(format!("| {} | {}", app.conn_status, app.queue_info)),
    ]);
    let header = Paragraph::new(status_line)
        .block(Block::default().borders(Borders::ALL).title("AGY Serviser v2 (Read-Only Zero-Secret)"));
    f.render_widget(header, chunks[0]);

    let mut chat_lines: Vec<Line<'_>> = Vec::new();
    for (role, text) in &app.messages {
        let role_color = match role.as_str() {
            "SERVISER" => Color::Yellow,
            "AI" => Color::Cyan,
            "ALAT" => Color::Blue,
            "CHECKPOINT" => Color::Green,
            "BLOKIRANO" | "GREŠKA" => Color::Red,
            _ => Color::Gray,
        };
        chat_lines.push(Line::from(vec![
            Span::styled(
                format!("[{role}] "),
                Style::default().fg(role_color).add_modifier(Modifier::BOLD),
            ),
            Span::raw(text.as_str()),
        ]));
    }
    if !app.streaming_buffer.is_empty() {
        chat_lines.push(Line::from(vec![
            Span::styled(
                "[AI] ",
                Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
            Span::raw(app.streaming_buffer.as_str()),
        ]));
    }

    let chat_height = chunks[1].height.saturating_sub(2) as usize;
    let scroll_y = chat_lines.len().saturating_sub(chat_height) as u16;
    let chat = Paragraph::new(chat_lines)
        .block(Block::default().borders(Borders::ALL).title("Dijagnostička sesija"))
        .wrap(Wrap { trim: false })
        .scroll((scroll_y, 0));
    f.render_widget(chat, chunks[1]);

    if !app.async_status.is_empty() {
        let async_bar = Paragraph::new(app.async_status.as_str())
            .style(Style::default().fg(Color::Yellow))
            .block(Block::default().borders(Borders::ALL));
        f.render_widget(async_bar, chunks[2]);
    }

    let input = Paragraph::new(app.input.as_str()).block(
        Block::default()
            .borders(Borders::ALL)
            .title("Unos (Enter: pošalji | F2: promeni servisera | Ctrl+C: otkaži | F10: izlaz)"),
    );
    f.render_widget(input, chunks[3]);

    if let Some(modal) = &app.approval_modal {
        let area = centered_rect(76, 45, f.area());
        f.render_widget(Clear, area);
        let text = vec![
            Line::from(Span::styled(
                format!("ZAHTEV ZA ODOBRENJE KOMANDE (rizik: {})", modal.risk_level),
                Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(format!("Shell: {}", modal.shell)),
            Line::from(Span::styled(
                format!("Komanda: {}", modal.command),
                Style::default().fg(Color::White).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(format!("Objašnjenje: {}", modal.explanation)),
            Line::from(""),
            Line::from(Span::styled(
                "[Y] Odobri i izvrši    |    [N / Esc] Odbij",
                Style::default().fg(Color::Cyan),
            )),
        ];
        let popup = Paragraph::new(text)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("Bezbednosna potvrda servisera"),
            )
            .wrap(Wrap { trim: false });
        f.render_widget(popup, area);
    } else if let Some(sw) = &app.switch_modal {
        let area = centered_rect(54, 25, f.area());
        f.render_widget(Clear, area);
        let text = vec![
            Line::from("Primopredaja sesije drugom serviseru"),
            Line::from(""),
            Line::from(Span::styled(
                format!("HANDOFF KOD: {}", sw.pairing_code),
                Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from("Novi serviser odobrava kod u ServiceHub-u. (Esc za zatvaranje)"),
        ];
        let popup = Paragraph::new(text)
            .block(Block::default().borders(Borders::ALL).title("Switch Technician"))
            .wrap(Wrap { trim: false });
        f.render_widget(popup, area);
    }
}

fn centered_rect(percent_x: u16, percent_y: u16, r: Rect) -> Rect {
    let popup_layout = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(r);
    Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(popup_layout[1])[1]
}
