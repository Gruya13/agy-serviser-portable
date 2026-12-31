mod backend;
mod state;
mod ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use serviser_core::config::{Channel, V2Config};
use serviser_core::hardware::collect_hardware_fingerprint;

use crate::backend::{BackendConfig, UiAction, spawn_backend};
use crate::state::GuiState;
use crate::ui::ServiserGuiApp;

#[derive(Debug, Parser)]
#[command(
    name = "serviser-gui",
    version,
    about = "AGY Serviser v2 — Zero-Secret Read-Only USB Desktop GUI (egui)"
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

    /// Pokretanje direktno u offline dijagnostičkom modu
    #[arg(long)]
    offline: bool,

    /// Podrazumevana putanja za eksplicitni offline Markdown export
    #[arg(long, default_value = "offline_izvestaj.md")]
    export: String,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let cfg = V2Config::load_from_path(args.config.as_deref())?;
    let override_ch = match args.channel.as_deref() {
        Some(raw) => Some(raw.parse::<Channel>()?),
        None => None,
    };
    let (channel, ch_cfg) = cfg.active_channel_config(override_ch);
    let fingerprint = collect_hardware_fingerprint(&cfg.shared_macs);

    let backend_cfg = BackendConfig {
        channel,
        channel_cfg: ch_cfg,
        explicit_hub_url: args.hub_url,
        auto_discovery: cfg.auto_discovery,
        shared_macs: cfg.shared_macs,
        fingerprint: fingerprint.clone(),
    };

    let start_offline = args.offline;
    let default_export = args.export;

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("AGY Serviser v2 — Zero-Secret USB")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([760.0, 500.0]),
        hardware_acceleration: eframe::HardwareAcceleration::Preferred,
        ..Default::default()
    };

    eframe::run_native(
        "AGY Serviser v2",
        native_options,
        Box::new(move |cc| {
            let mut state = GuiState::new(channel, fingerprint);
            let (action_tx, ev_rx) = spawn_backend(backend_cfg, cc.egui_ctx.clone());
            if start_offline {
                state.begin_offline(default_export);
                let _ = action_tx.send(UiAction::StartOffline);
            } else {
                let _ = action_tx.send(UiAction::StartOnline);
            }
            Ok(Box::new(ServiserGuiApp::new(state, action_tx, ev_rx)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Greška pri pokretanju GUI prozora: {e}"))?;

    Ok(())
}
