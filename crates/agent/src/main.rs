#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! ETAP MYS tahta ajanı ikili giriş noktası.

use agent::config::AgentConfig;
use agent::screenshot::run_capture_screen_to_stdout;
use agent::tray::run_tray_only;
use agent::voice_player::run_audio_player_from_stdin;
use agent::ws_client::run_agent;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();

    if args.iter().any(|arg| arg == "--capture-screen") {
        let max_width = parse_u32_flag(&args, "--max-width").unwrap_or(640);
        let quality = parse_u32_flag(&args, "--quality").unwrap_or(65) as u8;
        let code = run_capture_screen_to_stdout(max_width, quality);
        std::process::exit(code);
    }

    if args.iter().any(|arg| arg == "--audio-player") {
        let sample_rate = parse_u32_flag(&args, "--sample-rate").unwrap_or(16_000);
        let channels = parse_u32_flag(&args, "--channels").unwrap_or(1) as u16;
        let chime = args.iter().any(|arg| arg == "--chime");
        run_audio_player_from_stdin(sample_rate, channels, chime);
        return;
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    if args.iter().any(|arg| arg == "--tray-only") {
        run_tray_only().await;
        return;
    }

    let config = AgentConfig::from_args();
    run_agent(config).await;
}

fn parse_u32_flag(args: &[String], flag: &str) -> Option<u32> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .and_then(|w| w[1].parse::<u32>().ok())
}
