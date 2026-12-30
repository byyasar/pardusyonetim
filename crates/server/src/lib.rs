//! ETAP MYS merkezi sunucu kütüphanesi.

pub mod api;
pub mod auth;
pub mod config;
pub mod db;
pub mod media;
pub mod screenshot;
pub mod state;
pub mod static_files;
pub mod updates;
pub mod voice;
pub mod ws;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post};
use axum::Router;
use state::AppState;
use std::sync::Arc;
use tower_http::trace::TraceLayer;

/// Merkezi sunucu HTTP ve WebSocket yönlendiricisini oluşturur.
pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/login", post(api::login))
        .route("/api/logout", post(api::logout))
        .route("/api/me", get(api::me))
        .route("/api/boards", get(api::list_boards))
        .route("/api/boards/assign-group", post(api::assign_boards_group))
        .route(
            "/api/boards/{id}",
            patch(api::rename_board).delete(api::delete_board),
        )
        .route("/api/boards/{id}/group", patch(api::set_board_group))
        .route(
            "/api/boards/{id}/screenshot",
            get(screenshot::get_board_screenshot),
        )
        .route(
            "/api/groups",
            get(api::list_groups).post(api::create_group),
        )
        .route(
            "/api/groups/{id}",
            patch(api::update_group).delete(api::delete_group),
        )
        .route(
            "/api/screenshots/request",
            post(screenshot::request_screenshots),
        )
        .route(
            "/api/screenshots/meta",
            get(screenshot::list_screenshot_metas),
        )
        .route(
            "/api/agent/screenshot",
            post(screenshot::upload_agent_screenshot),
        )
        .route(
            "/api/announcements",
            get(api::list_announcements).post(api::create_announcement),
        )
        .route(
            "/api/announcements/{id}",
            get(api::get_announcement).delete(api::delete_announcement),
        )
        .route(
            "/api/announcements/{id}/retry",
            post(api::retry_announcement),
        )
        .route(
            "/api/announcements/{id}/export.csv",
            get(api::export_announcement_csv),
        )
        .route("/api/messages/recent", get(api::recent_messages))
        .route(
            "/api/settings/quick-replies",
            get(api::get_quick_replies).put(api::update_quick_replies),
        )
        .route("/api/agent/update/check", get(updates::check_update))
        .route(
            "/api/agent/update/download/{platform}",
            get(updates::download_update),
        )
        .route(
            "/api/agent/verify-admin-password",
            post(updates::verify_admin_password),
        )
        .route("/api/voice/status", get(voice::voice_status))
        .route("/api/voice/stop", post(voice::voice_stop))
        .route(
            "/api/voice/recordings",
            get(media::list_recordings).post(media::upload_and_play_recording),
        )
        .route(
            "/api/voice/recordings/{clip_id}/play",
            post(media::replay_recording),
        )
        .route(
            "/api/agent/clips/{clip_id}",
            get(media::download_audio_clip),
        )
        .route("/api/files/send", post(media::send_desktop_file))
        .route(
            "/api/agent/files/{transfer_id}",
            get(media::download_desktop_file),
        )
        .route("/ws/agent", get(ws::ws_agent_handler))
        .route("/ws/ui", get(ws::ws_ui_handler))
        .route("/ws/voice", get(voice::ws_voice_handler))
        .fallback(static_files::static_handler)
        .layer(DefaultBodyLimit::max(100 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
