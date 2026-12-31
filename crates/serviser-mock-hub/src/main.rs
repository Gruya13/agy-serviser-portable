use std::net::SocketAddr;

use clap::Parser;
use serviser_core::Channel;
use serviser_mock_hub::{MockHubOptions, start_mock_hub};
use tracing::info;

#[derive(Debug, Parser)]
#[command(name = "serviser-mock-hub", about = "Lokalni mock ServiceHub v2 server za testiranje")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8081")]
    bind: SocketAddr,

    #[arg(long, default_value = "staging")]
    channel: String,

    #[arg(long, default_value_t = true)]
    auto_approve: bool,

    #[arg(long, default_value_t = 500)]
    approve_delay_ms: u64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env().add_directive("info".parse()?))
        .init();

    let args = Args::parse();
    let channel: Channel = args.channel.parse()?;

    let handle = start_mock_hub(
        args.bind,
        MockHubOptions {
            environment: channel,
            auto_approve: args.auto_approve,
            approve_delay_ms: args.approve_delay_ms,
        },
    )
    .await;

    info!(
        "serviser-mock-hub aktivan na {} (kanal: {}, auto_approve: {})",
        handle.base_url, channel, args.auto_approve
    );
    tokio::signal::ctrl_c().await?;
    handle.shutdown();
    Ok(())
}
