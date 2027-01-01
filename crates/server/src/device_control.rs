//! Tahtalara uzaktan cihaz güç ve oturum kontrolü komutları gönderme uç noktası.

use crate::api::ApiError;
use crate::auth::AuthenticatedAdmin;
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use chrono::Utc;
use protocol::{DeviceControlAction, DeviceControlStatus, ServerToAgent, UiEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;
use tracing::info;
use uuid::Uuid;

pub const MAX_DELAY_SECS: u32 = 3600;
pub const MAX_CONTROL_MESSAGE_CHARS: usize = 240;

#[derive(Debug, Deserialize)]
pub struct DeviceControlRequest {
    pub board_ids: Vec<String>,
    pub action: DeviceControlAction,
    #[serde(default)]
    pub delay_secs: u32,
    pub message: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DeviceControlResponse {
    pub command_id: String,
    pub action: DeviceControlAction,
    pub delay_secs: u32,
    pub sent_boards: Vec<String>,
    pub offline_boards: Vec<String>,
}

/// `POST /api/boards/control` — Tekil veya toplu cihaz kontrol komutu gönderir.
pub async fn dispatch_device_control(
    AuthenticatedAdmin(username): AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<DeviceControlRequest>,
) -> Result<Json<DeviceControlResponse>, ApiError> {
    if req.board_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "Komut göndermek için en az bir tahta seçilmelidir.".to_string(),
        ));
    }

    if req.delay_secs > MAX_DELAY_SECS {
        return Err(ApiError::BadRequest(format!(
            "Gecikme süresi en fazla {MAX_DELAY_SECS} saniye olabilir."
        )));
    }

    let clean_message = match req.message.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => {
            if text.chars().count() > MAX_CONTROL_MESSAGE_CHARS {
                return Err(ApiError::BadRequest(format!(
                    "Uyarı mesajı en fazla {MAX_CONTROL_MESSAGE_CHARS} karakter olabilir."
                )));
            }
            Some(text.to_string())
        }
    };

    let command_id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    let mut seen = HashSet::new();
    let mut sent_boards = Vec::new();
    let mut offline_boards = Vec::new();

    for board_id in req.board_ids {
        if !seen.insert(board_id.clone()) {
            continue;
        }

        let sent = state
            .send_to_agent(
                &board_id,
                ServerToAgent::DeviceControl {
                    command_id: command_id.clone(),
                    action: req.action,
                    delay_secs: req.delay_secs,
                    message: clean_message.clone(),
                },
            )
            .await;

        if sent {
            sent_boards.push(board_id);
        } else {
            let board_name = state
                .db
                .get_board(&board_id)
                .await
                .ok()
                .flatten()
                .map(|b| b.name)
                .unwrap_or_else(|| board_id.clone());
            state.broadcast_ui(UiEvent::DeviceControlUpdated(DeviceControlStatus {
                command_id: command_id.clone(),
                board_id: board_id.clone(),
                board_name,
                action: req.action,
                ok: false,
                error: Some("Tahta çevrimdışı".to_string()),
                updated_at: now.clone(),
            }));
            offline_boards.push(board_id);
        }
    }

    info!(
        %username,
        %command_id,
        action = ?req.action,
        delay_secs = req.delay_secs,
        sent = sent_boards.len(),
        offline = offline_boards.len(),
        "Cihaz kontrol komutu gönderildi"
    );

    Ok(Json(DeviceControlResponse {
        command_id,
        action: req.action,
        delay_secs: req.delay_secs,
        sent_boards,
        offline_boards,
    }))
}
