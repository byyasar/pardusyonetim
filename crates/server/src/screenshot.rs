//! Periyodik / isteğe bağlı ekran görüntüsü önizleme uç noktaları.

use crate::auth::{constant_time_eq, extract_bearer_token, AuthenticatedAdmin};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use protocol::{ScreenshotMeta, ServerToAgent, UiEvent};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

const MAX_SCREENSHOT_BYTES: usize = 2 * 1024 * 1024;

fn verify_agent_token(headers: &HeaderMap, expected: &str) -> bool {
    extract_bearer_token(headers)
        .map(|provided| constant_time_eq(provided.as_bytes(), expected.as_bytes()))
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
pub struct RequestScreenshotsBody {
    pub board_ids: Vec<String>,
    pub max_width: Option<u32>,
    pub quality: Option<u8>,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize)]
pub struct UploadScreenshotQuery {
    pub board_id: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub is_locked: bool,
    #[serde(default)]
    pub error: Option<String>,
}

/// `POST /api/screenshots/request` — Yalnızca çevrimiçi hedef tahtalardan anlık ekran görüntüsü ister.
pub async fn request_screenshots(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<RequestScreenshotsBody>,
) -> Response {
    let max_width = req.max_width.unwrap_or(640).clamp(240, 1920);
    let quality = req.quality.unwrap_or(65).clamp(30, 92);
    let request_id = Uuid::new_v4().to_string();

    let mut seen = HashSet::new();
    let mut requested = Vec::new();

    for raw_id in req.board_ids {
        let board_id = raw_id.trim().to_string();
        if board_id.is_empty() || !seen.insert(board_id.clone()) {
            continue;
        }
        if !state.is_board_online(&board_id).await {
            continue;
        }
        if !state.allow_screenshot_request(&board_id, req.force).await {
            continue;
        }
        let sent = state
            .send_to_agent(
                &board_id,
                ServerToAgent::CaptureScreenshot {
                    request_id: request_id.clone(),
                    max_width,
                    quality,
                },
            )
            .await;
        if sent {
            requested.push(board_id);
        }
    }

    (
        StatusCode::OK,
        Json(json!({
            "request_id": request_id,
            "requested_count": requested.len(),
            "requested_boards": requested,
        })),
    )
        .into_response()
}

/// `GET /api/screenshots/meta` — Önbellekteki son ekran görüntüsü üst verilerini döndürür.
pub async fn list_screenshot_metas(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Json<Vec<ScreenshotMeta>> {
    Json(state.list_screenshot_metas().await)
}

/// `GET /api/boards/{id}/screenshot` — Önbellekteki son JPEG ekran görüntüsünü döndürür.
pub async fn get_board_screenshot(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(board_id): AxumPath<String>,
) -> Response {
    let Some(cached) = state.get_screenshot(&board_id).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(jpeg) = cached.jpeg else {
        return StatusCode::NO_CONTENT.into_response();
    };

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store, max-age=0"),
        ],
        jpeg,
    )
        .into_response()
}

/// `POST /api/agent/screenshot` — Ajanın çektiği JPEG ekran görüntüsünü (veya hata durumunu) alır.
pub async fn upload_agent_screenshot(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Query(query): Query<UploadScreenshotQuery>,
    body: Bytes,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }

    let board_id = query.board_id.trim().to_string();
    if board_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "board_id gereklidir." })),
        )
            .into_response();
    }

    if body.len() > MAX_SCREENSHOT_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "Ekran görüntüsü boyutu 2 MB sınırını aşıyor." })),
        )
            .into_response();
    }

    let error = query
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(160).collect::<String>());

    let jpeg = if error.is_none() && !body.is_empty() {
        Some(body)
    } else {
        None
    };

    let meta = ScreenshotMeta {
        board_id: board_id.clone(),
        captured_at: Utc::now().to_rfc3339(),
        width: query.width,
        height: query.height,
        size_bytes: jpeg.as_ref().map(|b| b.len()).unwrap_or(0),
        is_locked: query.is_locked,
        error,
    };

    state
        .store_screenshot(board_id, meta.clone(), jpeg)
        .await;
    state.broadcast_ui(UiEvent::ScreenshotUpdated(meta));

    StatusCode::NO_CONTENT.into_response()
}
