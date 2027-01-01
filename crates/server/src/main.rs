//! ETAP MYS merkezi sunucu çalıştırılabilir dosyası.

use server::build_router;
use server::config::Config;
use server::db::Db;
use server::state::AppState;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("server=info,tower_http=info")),
        )
        .init();

    let config = Config::from_env();
    let bind_addr = config.bind_addr.clone();

    let db = match Db::connect(&config.database_url).await {
        Ok(db) => db,
        Err(err) => {
            error!("Veritabanına bağlanılamadı ({}): {err}", config.database_url);
            std::process::exit(1);
        }
    };

    if let Err(err) = db.set_all_boards_offline().await {
        error!("Açılışta tahtalar çevrimdışı işaretlenemedi: {err}");
        std::process::exit(1);
    }

    let discovery_cfg = config.clone();
    let state = Arc::new(AppState::new(db, config));
    let app = build_router(state);

    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(listener) => listener,
        Err(err) => {
            error!("Sunucu {bind_addr} adresine bağlanamadı: {err}");
            std::process::exit(1);
        }
    };

    server::discovery::spawn_discovery_responder(discovery_cfg);
    info!("ETAP MYS merkezi sunucu http://{bind_addr} adresinde dinliyor");

    if let Err(err) = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await
    {
        error!("Sunucu çalışma hatası: {err}");
        std::process::exit(1);
    }
}
