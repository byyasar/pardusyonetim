#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! ETAP MYS tahta ajanı ikili giriş noktası.

use agent::config::AgentConfig;
use agent::tray::run_tray_only;
use agent::ws_client::run_agent;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    if std::env::args().any(|arg| arg == "--tray-only") {
        run_tray_only().await;
        return;
    }

    let config = AgentConfig::from_args();
    run_agent(config).await;
}
