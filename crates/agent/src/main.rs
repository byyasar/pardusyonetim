//! ETAP MYS tahta ajanı ikili giriş noktası.

use agent::config::AgentConfig;
use agent::ws_client::run_agent;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let config = AgentConfig::from_args();
    run_agent(config).await;
}
