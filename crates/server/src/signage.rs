//! Duyuru Panosu (Kilit Ekranı) ve Teneffüs Panosu REST uç noktaları + belge dönüştürücü.

use crate::auth::{constant_time_eq, extract_bearer_token, AuthenticatedAdmin};
use crate::media::sanitize_file_name;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use chrono::{Duration, Utc};
use protocol::{
    parse_hhmm_to_minutes, BreakMediaType, ManualBreakOverride, SignageCapabilities,
    SignageSettings, SlideAsset, TargetType, MAX_TICKER_CHARS, SIGNAGE_PLAYER_HTML,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use tracing::{info, warn};
use uuid::Uuid;

fn verify_agent_token(headers: &HeaderMap, expected: &str) -> bool {
    extract_bearer_token(headers)
        .map(|provided| constant_time_eq(provided.as_bytes(), expected.as_bytes()))
        .unwrap_or(false)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn clean_opt_str(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn find_executable(candidates: &[&str]) -> Option<String> {
    for cand in candidates {
        let p = Path::new(cand);
        if p.is_absolute() {
            if p.is_file() {
                return Some((*cand).to_string());
            }
            continue;
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let full = dir.join(cand);
                if full.is_file() {
                    return Some(full.to_string_lossy().to_string());
                }
            }
        }
    }
    None
}

/// Sunucuda kurulu PDF ve Office dönüştürücülerini tespit eder.
pub fn detect_capabilities() -> SignageCapabilities {
    let pdf_converter = find_executable(&[
        "pdftoppm",
        "/opt/homebrew/bin/pdftoppm",
        "/usr/local/bin/pdftoppm",
        "/usr/bin/pdftoppm",
        "mutool",
        "gs",
    ]);
    let office_converter = find_executable(&[
        "soffice",
        "libreoffice",
        "/Applications/LibreOffice.app/Contents/MacOS/soffice",
        "/opt/homebrew/bin/soffice",
        "/usr/bin/soffice",
        "/usr/bin/libreoffice",
    ]);
    SignageCapabilities {
        pdf_converter,
        office_converter,
    }
}

/// `GET /signage-player.html` — Yönetici tarayıcı canlı önizleme sayfası.
pub async fn signage_player_page(_admin: AuthenticatedAdmin) -> Html<&'static str> {
    Html(SIGNAGE_PLAYER_HTML)
}

/// `GET /api/signage/capabilities` — Sunucudaki belge dönüştürme yeteneklerini döndürür.
pub async fn get_capabilities(_admin: AuthenticatedAdmin) -> Json<SignageCapabilities> {
    Json(detect_capabilities())
}

/// `GET /api/signage/overview` — Panelin tek seferde tüm pano verilerini yüklemesi için özet uç nokta.
pub async fn get_overview(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    let settings = match state.db.get_signage_settings().await {
        Ok(v) => v,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Pano ayarları okunamadı: {e}") })),
            )
                .into_response();
        }
    };
    let lockscreen_posters = state.db.list_lockscreen_posters().await.unwrap_or_default();
    let break_schedules = state.db.list_break_schedules().await.unwrap_or_default();
    let break_media = state.db.list_break_media().await.unwrap_or_default();
    let tickers = state.db.list_ticker_items().await.unwrap_or_default();
    let manual_override = state.get_manual_break_override().await;
    let board_statuses = state.list_signage_statuses().await;
    let capabilities = detect_capabilities();

    Json(json!({
        "settings": settings,
        "lockscreen_posters": lockscreen_posters,
        "break_schedules": break_schedules,
        "break_media": break_media,
        "tickers": tickers,
        "manual_override": manual_override,
        "board_statuses": board_statuses,
        "capabilities": capabilities,
    }))
    .into_response()
}

/// `GET /api/signage/preview-state` — Tarayıcıda Canlı Pano Önizleme sayfasının tükettiği JSON durum.
pub async fn get_preview_state(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    let settings = state.db.get_signage_settings().await.unwrap_or_default();
    let media = state.db.list_break_media().await.unwrap_or_default();
    let tickers = state.db.list_ticker_items().await.unwrap_or_default();
    let now_ms = Utc::now().timestamp_millis();

    let mut items = Vec::new();
    for m in media.into_iter().filter(|m| m.enabled) {
        match m.media_type {
            BreakMediaType::Image => {
                items.push(json!({
                    "kind": "image",
                    "title": m.title,
                    "url": format!("/api/signage/media/{}/preview", m.id),
                    "duration_secs": m.duration_secs,
                    "indicator": null,
                }));
            }
            BreakMediaType::Video => {
                items.push(json!({
                    "kind": "video",
                    "title": m.title,
                    "url": format!("/api/signage/media/{}/preview", m.id),
                    "duration_secs": m.duration_secs,
                    "indicator": format!("🎬 {}", m.title),
                }));
            }
            BreakMediaType::Presentation => {
                let total = m.slides.len();
                for s in &m.slides {
                    items.push(json!({
                        "kind": "image",
                        "title": m.title,
                        "url": format!("/api/signage/media/{}/slide/{}/preview", m.id, s.index),
                        "duration_secs": m.duration_secs,
                        "indicator": format!("{} — Slayt {} / {}", m.title, s.index, total),
                    }));
                }
            }
        }
    }

    let ticker_texts: Vec<String> = tickers
        .into_iter()
        .filter(|t| t.enabled)
        .map(|t| t.text)
        .collect();

    Json(json!({
        "server_now_ms": now_ms,
        "ends_at_ms": now_ms + 10 * 60 * 1000,
        "break_label": "Canlı Önizleme (Teneffüs Panosu)",
        "school_name": settings.school_name,
        "theme": settings.theme,
        "ticker_speed": settings.ticker_speed,
        "video_muted": settings.video_muted,
        "show_clock": settings.show_clock,
        "show_countdown": settings.show_countdown,
        "allow_teacher_dismiss": true,
        "tickers": ticker_texts,
        "items": items,
    }))
    .into_response()
}

// ============================================================================
// Ayarlar & Manuel Tetikleme
// ============================================================================

pub async fn get_settings(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    match state.db.get_signage_settings().await {
        Ok(s) => Json(s).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Ayarlar okunamadı: {e}") })),
        )
            .into_response(),
    }
}

pub async fn update_settings(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(mut req): Json<SignageSettings>,
) -> Response {
    req.school_name = req.school_name.trim().chars().take(100).collect();
    if req.school_name.is_empty() {
        req.school_name = "ETAP Akıllı Tahta Panosu".to_string();
    }
    if !matches!(req.ticker_speed.as_str(), "slow" | "normal" | "fast") {
        req.ticker_speed = "normal".to_string();
    }
    if !matches!(req.theme.as_str(), "dark" | "light") {
        req.theme = "dark".to_string();
    }
    match state.db.set_signage_settings(&req).await {
        Ok(saved) => {
            info!(admin = %admin.0, "Pano ayarları güncellendi");
            state.sync_signage_to_all_agents().await;
            Json(saved).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Ayarlar kaydedilemedi: {e}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct ManualBreakRequest {
    pub active: bool,
    #[serde(default = "default_manual_mins")]
    pub duration_mins: u32,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub target_type: TargetType,
    #[serde(default)]
    pub target_id: Option<String>,
}

fn default_manual_mins() -> u32 {
    10
}

pub async fn set_manual_break(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<ManualBreakRequest>,
) -> Response {
    if !req.active {
        state.set_manual_break_override(None).await;
        info!(admin = %admin.0, "Manuel teneffüs panosu durduruldu");
        state.sync_signage_to_all_agents().await;
        return Json(json!({ "active": false, "manual_override": null })).into_response();
    }

    let mins = req.duration_mins.clamp(1, 240);
    let label = clean_opt_str(req.label).unwrap_or_else(|| "Manuel Teneffüs Panosu".to_string());
    let ends_at = (Utc::now() + Duration::minutes(i64::from(mins))).to_rfc3339();
    let ov = ManualBreakOverride {
        active: true,
        label,
        ends_at_utc: ends_at,
        target_type: req.target_type,
        target_id: clean_opt_str(req.target_id),
    };
    state.set_manual_break_override(Some(ov.clone())).await;
    info!(admin = %admin.0, mins, "Manuel teneffüs panosu başlatıldı");
    state.sync_signage_to_all_agents().await;
    Json(json!({ "active": true, "manual_override": ov })).into_response()
}

// ============================================================================
// Kilit Ekranı Duyuru Görselleri
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct UploadLockscreenQuery {
    pub file_name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub starts_at: Option<String>,
    #[serde(default)]
    pub ends_at: Option<String>,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub target_type: TargetType,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateLockscreenRequest {
    pub title: Option<String>,
    pub starts_at: Option<Option<String>>,
    pub ends_at: Option<Option<String>>,
    pub priority: Option<i32>,
    pub target_type: Option<TargetType>,
    pub target_id: Option<Option<String>>,
    pub enabled: Option<bool>,
}

fn default_true() -> bool {
    true
}

fn image_ext_and_mime(file_name: &str) -> Option<(&'static str, &'static str)> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => Some(("jpg", "image/jpeg")),
        "png" => Some(("png", "image/png")),
        "webp" => Some(("webp", "image/webp")),
        _ => None,
    }
}

pub async fn list_lockscreen_posters(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    match state.db.list_lockscreen_posters().await {
        Ok(list) => Json(list).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Kilit ekranı listesi alınamadı: {e}") })),
        )
            .into_response(),
    }
}

pub async fn upload_lockscreen_poster(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Query(q): Query<UploadLockscreenQuery>,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Boş görsel yüklenemez." })),
        )
            .into_response();
    }
    let Some(safe_name) = sanitize_file_name(&q.file_name) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Geçersiz dosya adı." })),
        )
            .into_response();
    };
    let Some((ext, mime)) = image_ext_and_mime(&safe_name) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Kilit ekranı için yalnızca JPG, PNG veya WebP görsel desteklenir." })),
        )
            .into_response();
    };

    let id = Uuid::new_v4().to_string();
    let dir = PathBuf::from("uploads").join("signage").join("lockscreen");
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        warn!("uploads/signage/lockscreen oluşturulamadı: {e}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Sunucu depolama dizini oluşturulamadı." })),
        )
            .into_response();
    }
    let disk_path = dir.join(format!("{id}.{ext}"));
    if let Err(e) = tokio::fs::write(&disk_path, &body).await {
        warn!("Kilit ekranı görseli diske yazılamadı: {e}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Görsel diske kaydedilemedi." })),
        )
            .into_response();
    }

    let sha256 = sha256_hex(&body);
    let title = clean_opt_str(q.title).unwrap_or_else(|| safe_name.clone());
    let starts_at = clean_opt_str(q.starts_at);
    let ends_at = clean_opt_str(q.ends_at);
    let target_id = if q.target_type == TargetType::All {
        None
    } else {
        clean_opt_str(q.target_id)
    };

    match state
        .db
        .create_lockscreen_poster(
            &id,
            &title,
            &safe_name,
            &disk_path.to_string_lossy(),
            mime,
            &sha256,
            starts_at.as_deref(),
            ends_at.as_deref(),
            q.priority,
            &q.target_type,
            target_id.as_deref(),
            q.enabled,
            &admin.0,
        )
        .await
    {
        Ok(poster) => {
            info!(id = %poster.id, title = %poster.title, admin = %admin.0, "Kilit ekranı duyuru görseli eklendi");
            state.sync_signage_to_all_agents().await;
            (StatusCode::CREATED, Json(poster)).into_response()
        }
        Err(e) => {
            let _ = tokio::fs::remove_file(&disk_path).await;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Veritabanına kaydedilemedi: {e}") })),
            )
                .into_response()
        }
    }
}

pub async fn update_lockscreen_poster(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateLockscreenRequest>,
) -> Response {
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let starts_ref = req
        .starts_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let ends_ref = req
        .ends_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let target_id_ref = req
        .target_id
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));

    match state
        .db
        .update_lockscreen_poster(
            &id,
            title,
            starts_ref,
            ends_ref,
            req.priority,
            req.target_type.as_ref(),
            target_id_ref,
            req.enabled,
        )
        .await
    {
        Ok(Some(updated)) => {
            state.sync_signage_to_all_agents().await;
            Json(updated).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Kilit ekranı görseli bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Güncelleme hatası: {e}") })),
        )
            .into_response(),
    }
}

pub async fn delete_lockscreen_poster(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.delete_lockscreen_poster(&id).await {
        Ok(Some(path)) => {
            let _ = tokio::fs::remove_file(&path).await;
            state.sync_signage_to_all_agents().await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Kilit ekranı görseli bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Silme hatası: {e}") })),
        )
            .into_response(),
    }
}

async fn serve_file_bytes(path: &str, mime: &str) -> Response {
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, mime.to_string()),
                (header::CACHE_CONTROL, "public, max-age=3600".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Dosya diskte bulunamadı." })),
        )
            .into_response(),
    }
}

pub async fn preview_lockscreen_poster(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.get_lockscreen_poster_file(&id).await {
        Ok(Some((path, mime))) => serve_file_bytes(&path, &mime).await,
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Görsel bulunamadı." })),
        )
            .into_response(),
    }
}

pub async fn agent_download_lockscreen(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }
    match state.db.get_lockscreen_poster_file(&id).await {
        Ok(Some((path, mime))) => serve_file_bytes(&path, &mime).await,
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Görsel bulunamadı." })),
        )
            .into_response(),
    }
}

// ============================================================================
// Teneffüs / Zil Programı Çizelgesi
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct CreateScheduleRequest {
    pub label: String,
    #[serde(default = "default_weekdays_mask")]
    pub days_mask: u8,
    pub start_time: String,
    pub end_time: String,
    #[serde(default)]
    pub target_type: TargetType,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_weekdays_mask() -> u8 {
    31 // Pzt-Cum
}

#[derive(Debug, Deserialize)]
pub struct UpdateScheduleRequest {
    pub label: Option<String>,
    pub days_mask: Option<u8>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub target_type: Option<TargetType>,
    pub target_id: Option<Option<String>>,
    pub enabled: Option<bool>,
}

pub async fn list_schedules(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    match state.db.list_break_schedules().await {
        Ok(list) => Json(list).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Çizelge alınamadı: {e}") })),
        )
            .into_response(),
    }
}

pub async fn create_schedule(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateScheduleRequest>,
) -> Response {
    let label = req.label.trim();
    if label.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Teneffüs adı boş olamaz." })),
        )
            .into_response();
    }
    let Some(start_min) = parse_hhmm_to_minutes(&req.start_time) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Başlangıç saati HH:MM biçiminde olmalıdır." })),
        )
            .into_response();
    };
    let Some(end_min) = parse_hhmm_to_minutes(&req.end_time) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Bitiş saati HH:MM biçiminde olmalıdır." })),
        )
            .into_response();
    };
    if end_min <= start_min {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Bitiş saati başlangıç saatinden büyük olmalıdır." })),
        )
            .into_response();
    }
    if req.days_mask == 0 || req.days_mask > 127 {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "En az bir gün seçilmelidir." })),
        )
            .into_response();
    }
    let target_id = if req.target_type == TargetType::All {
        None
    } else {
        clean_opt_str(req.target_id)
    };

    match state
        .db
        .create_break_schedule(
            label,
            req.days_mask,
            req.start_time.trim(),
            req.end_time.trim(),
            &req.target_type,
            target_id.as_deref(),
            req.enabled,
        )
        .await
    {
        Ok(slot) => {
            state.sync_signage_to_all_agents().await;
            (StatusCode::CREATED, Json(slot)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Çizelge kaydedilemedi: {e}") })),
        )
            .into_response(),
    }
}

pub async fn update_schedule(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateScheduleRequest>,
) -> Response {
    if let Some(ref st) = req.start_time {
        if parse_hhmm_to_minutes(st).is_none() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Geçersiz başlangıç saati." })),
            )
                .into_response();
        }
    }
    if let Some(ref et) = req.end_time {
        if parse_hhmm_to_minutes(et).is_none() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Geçersiz bitiş saati." })),
            )
                .into_response();
        }
    }
    let target_id_ref = req
        .target_id
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    match state
        .db
        .update_break_schedule(
            &id,
            req.label.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            req.days_mask,
            req.start_time.as_deref().map(str::trim),
            req.end_time.as_deref().map(str::trim),
            req.target_type.as_ref(),
            target_id_ref,
            req.enabled,
        )
        .await
    {
        Ok(Some(slot)) => {
            state.sync_signage_to_all_agents().await;
            Json(slot).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Zaman dilimi bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Güncelleme hatası: {e}") })),
        )
            .into_response(),
    }
}

pub async fn delete_schedule(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.delete_break_schedule(&id).await {
        Ok(true) => {
            state.sync_signage_to_all_agents().await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Zaman dilimi bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Silme hatası: {e}") })),
        )
            .into_response(),
    }
}

// ============================================================================
// Teneffüs Panosu Medyaları (Resim, Video, PDF, PPTX, ODP)
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct UploadBreakMediaQuery {
    pub file_name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default = "default_media_duration")]
    pub duration_secs: u32,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub starts_at: Option<String>,
    #[serde(default)]
    pub ends_at: Option<String>,
    #[serde(default)]
    pub target_type: TargetType,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_media_duration() -> u32 {
    10
}

#[derive(Debug, Deserialize)]
pub struct UpdateBreakMediaRequest {
    pub title: Option<String>,
    pub duration_secs: Option<u32>,
    pub sort_order: Option<i32>,
    pub starts_at: Option<Option<String>>,
    pub ends_at: Option<Option<String>>,
    pub target_type: Option<TargetType>,
    pub target_id: Option<Option<String>>,
    pub enabled: Option<bool>,
}

fn classify_media_file(file_name: &str) -> Option<(BreakMediaType, &'static str, &'static str)> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => Some((BreakMediaType::Image, "jpg", "image/jpeg")),
        "png" => Some((BreakMediaType::Image, "png", "image/png")),
        "webp" => Some((BreakMediaType::Image, "webp", "image/webp")),
        "gif" => Some((BreakMediaType::Image, "gif", "image/gif")),
        "mp4" => Some((BreakMediaType::Video, "mp4", "video/mp4")),
        "webm" => Some((BreakMediaType::Video, "webm", "video/webm")),
        "mov" => Some((BreakMediaType::Video, "mov", "video/quicktime")),
        "pdf" => Some((BreakMediaType::Presentation, "pdf", "application/pdf")),
        "pptx" => Some((
            BreakMediaType::Presentation,
            "pptx",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        )),
        "odp" => Some((
            BreakMediaType::Presentation,
            "odp",
            "application/vnd.oasis.opendocument.presentation",
        )),
        _ => None,
    }
}

/// PDF, PPTX veya ODP dosyasını JPEG slaytlarına dönüştürür.
fn convert_presentation_to_slides(
    media_id: &str,
    source_path: &Path,
    ext: &str,
    slides_dir: &Path,
) -> Result<Vec<SlideAsset>, String> {
    let caps = detect_capabilities();
    std::fs::create_dir_all(slides_dir)
        .map_err(|e| format!("Slayt dizini oluşturulamadı: {e}"))?;

    let pdf_path: PathBuf = if ext == "pdf" {
        source_path.to_path_buf()
    } else {
        let Some(soffice) = caps.office_converter else {
            return Err(
                "PPTX/ODP dönüştürme için sunucuda LibreOffice (soffice) kurulu değil. macOS: 'brew install --cask libreoffice', Pardus/Debian: 'sudo apt install libreoffice-impress' kurun veya dosyayı PDF olarak yükleyin."
                    .to_string(),
            );
        };
        let status = Command::new(&soffice)
            .args([
                "--headless",
                "--convert-to",
                "pdf",
                "--outdir",
                &slides_dir.to_string_lossy(),
                &source_path.to_string_lossy(),
            ])
            .output()
            .map_err(|e| format!("LibreOffice çalıştırılamadı: {e}"))?;
        if !status.status.success() {
            let stderr = String::from_utf8_lossy(&status.stderr);
            return Err(format!("LibreOffice PDF dönüşümü başarısız: {stderr}"));
        }
        let stem = source_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("source");
        let generated = slides_dir.join(format!("{stem}.pdf"));
        if !generated.exists() {
            return Err("LibreOffice çıktı PDF dosyası oluşturmadı.".to_string());
        }
        generated
    };

    let Some(pdf_tool) = caps.pdf_converter else {
        return Err(
            "PDF slayt dönüşümü için sunucuda 'pdftoppm' (poppler-utils) kurulu değil."
                .to_string(),
        );
    };

    let tool_name = Path::new(&pdf_tool)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    let output_prefix = slides_dir.join("slide");
    let conv_out = if tool_name.contains("pdftoppm") {
        Command::new(&pdf_tool)
            .args([
                "-jpeg",
                "-r",
                "150",
                "-scale-to-x",
                "1920",
                "-scale-to-y",
                "-1",
                &pdf_path.to_string_lossy(),
                &output_prefix.to_string_lossy(),
            ])
            .output()
    } else if tool_name.contains("mutool") {
        Command::new(&pdf_tool)
            .args([
                "draw",
                "-r",
                "150",
                "-o",
                &slides_dir.join("slide-%03d.jpg").to_string_lossy(),
                &pdf_path.to_string_lossy(),
            ])
            .output()
    } else {
        Command::new(&pdf_tool)
            .args([
                "-dNOPAUSE",
                "-dBATCH",
                "-sDEVICE=jpeg",
                "-r150",
                &format!("-sOutputFile={}", slides_dir.join("slide-%03d.jpg").display()),
                &pdf_path.to_string_lossy(),
            ])
            .output()
    }
    .map_err(|e| format!("PDF dönüştürücü çalıştırılamadı: {e}"))?;

    if !conv_out.status.success() {
        let stderr = String::from_utf8_lossy(&conv_out.stderr);
        return Err(format!("PDF slayt dönüşümü başarısız: {stderr}"));
    }

    // Geçici dönüştürülmüş PDF'i temizle (PPTX/ODP ise)
    if ext != "pdf" {
        let _ = std::fs::remove_file(&pdf_path);
    }

    let mut jpg_files: Vec<PathBuf> = std::fs::read_dir(slides_dir)
        .map_err(|e| format!("Slayt dizini okunamadı: {e}"))?
        .filter_map(|e| e.ok().map(|ent| ent.path()))
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
                .unwrap_or(false)
        })
        .collect();
    jpg_files.sort();

    if jpg_files.is_empty() {
        return Err("Sunumdan hiç slayt üretilemedi (dosya bozuk veya boş olabilir).".to_string());
    }

    // Slaytları düzenli slide_001.jpg, slide_002.jpg ... olarak yeniden adlandır
    let mut slides = Vec::with_capacity(jpg_files.len());
    for (idx, src) in jpg_files.into_iter().enumerate() {
        let slide_num = (idx + 1) as u32;
        let canonical = slides_dir.join(format!("slide_{slide_num:03}.jpg"));
        if src != canonical {
            std::fs::rename(&src, &canonical)
                .map_err(|e| format!("Slayt dosyası adlandırılamadı: {e}"))?;
        }
        let bytes = std::fs::read(&canonical)
            .map_err(|e| format!("Slayt dosyası okunamadı: {e}"))?;
        let hash = sha256_hex(&bytes);
        slides.push(SlideAsset {
            index: slide_num,
            download_path: format!("/api/agent/signage/media/{media_id}/slide/{slide_num}"),
            sha256: hash,
        });
    }

    Ok(slides)
}

pub async fn list_break_media(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    match state.db.list_break_media().await {
        Ok(list) => Json(list).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Medya listesi alınamadı: {e}") })),
        )
            .into_response(),
    }
}

pub async fn upload_break_media(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Query(q): Query<UploadBreakMediaQuery>,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Boş dosya yüklenemez." })),
        )
            .into_response();
    }
    let Some(safe_name) = sanitize_file_name(&q.file_name) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Geçersiz dosya adı." })),
        )
            .into_response();
    };
    let Some((media_type, ext, mime)) = classify_media_file(&safe_name) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": "Desteklenen biçimler: Resim (JPG, PNG, WebP, GIF), Video (MP4, WebM, MOV) ve Sunum (PDF, PPTX, ODP)."
            })),
        )
            .into_response();
    };

    let id = Uuid::new_v4().to_string();
    let item_dir = PathBuf::from("uploads")
        .join("signage")
        .join("media")
        .join(&id);
    if let Err(e) = tokio::fs::create_dir_all(&item_dir).await {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Depolama dizini oluşturulamadı: {e}") })),
        )
            .into_response();
    }

    let source_path = item_dir.join(format!("source.{ext}"));
    if let Err(e) = tokio::fs::write(&source_path, &body).await {
        let _ = tokio::fs::remove_dir_all(&item_dir).await;
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Dosya kaydedilemedi: {e}") })),
        )
            .into_response();
    }

    let sha256 = sha256_hex(&body);
    let slides = if media_type == BreakMediaType::Presentation {
        let id_clone = id.clone();
        let src_clone = source_path.clone();
        let slides_dir = item_dir.join("slides");
        let ext_str = ext.to_string();
        match tokio::task::spawn_blocking(move || {
            convert_presentation_to_slides(&id_clone, &src_clone, &ext_str, &slides_dir)
        })
        .await
        {
            Ok(Ok(s)) => s,
            Ok(Err(err_msg)) => {
                let _ = tokio::fs::remove_dir_all(&item_dir).await;
                return (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "error": err_msg })),
                )
                    .into_response();
            }
            Err(e) => {
                let _ = tokio::fs::remove_dir_all(&item_dir).await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(json!({ "error": format!("Dönüştürme görevi hatası: {e}") })),
                )
                    .into_response();
            }
        }
    } else {
        Vec::new()
    };

    let title = clean_opt_str(q.title).unwrap_or_else(|| safe_name.clone());
    let starts_at = clean_opt_str(q.starts_at);
    let ends_at = clean_opt_str(q.ends_at);
    let target_id = if q.target_type == TargetType::All {
        None
    } else {
        clean_opt_str(q.target_id)
    };
    let duration_secs = q.duration_secs.clamp(3, 600);

    match state
        .db
        .create_break_media(
            &id,
            &title,
            media_type,
            &safe_name,
            &source_path.to_string_lossy(),
            mime,
            &sha256,
            duration_secs,
            &slides,
            q.sort_order,
            starts_at.as_deref(),
            ends_at.as_deref(),
            &q.target_type,
            target_id.as_deref(),
            q.enabled,
            &admin.0,
        )
        .await
    {
        Ok(item) => {
            info!(
                id = %item.id,
                title = %item.title,
                media_type = item.media_type.as_str(),
                slides = item.slide_count,
                admin = %admin.0,
                "Teneffüs panosu medyası eklendi"
            );
            state.sync_signage_to_all_agents().await;
            (StatusCode::CREATED, Json(item)).into_response()
        }
        Err(e) => {
            let _ = tokio::fs::remove_dir_all(&item_dir).await;
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Veritabanına kaydedilemedi: {e}") })),
            )
                .into_response()
        }
    }
}

pub async fn update_break_media(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateBreakMediaRequest>,
) -> Response {
    let starts_ref = req
        .starts_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let ends_ref = req
        .ends_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let target_id_ref = req
        .target_id
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));

    match state
        .db
        .update_break_media(
            &id,
            req.title.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            req.duration_secs,
            req.sort_order,
            starts_ref,
            ends_ref,
            req.target_type.as_ref(),
            target_id_ref,
            req.enabled,
        )
        .await
    {
        Ok(Some(item)) => {
            state.sync_signage_to_all_agents().await;
            Json(item).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Medya öğesi bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Güncelleme hatası: {e}") })),
        )
            .into_response(),
    }
}

pub async fn delete_break_media(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.delete_break_media(&id).await {
        Ok(Some(path)) => {
            if let Some(parent) = Path::new(&path).parent() {
                let _ = tokio::fs::remove_dir_all(parent).await;
            } else {
                let _ = tokio::fs::remove_file(&path).await;
            }
            state.sync_signage_to_all_agents().await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Medya öğesi bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Silme hatası: {e}") })),
        )
            .into_response(),
    }
}

pub async fn preview_break_media(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.get_break_media_file(&id).await {
        Ok(Some((path, mime, BreakMediaType::Presentation))) => {
            // Sunum kart önizlemesi olarak 1. slaytı döndür
            if let Some(parent) = Path::new(&path).parent() {
                let first_slide = parent.join("slides").join("slide_001.jpg");
                if first_slide.exists() {
                    return serve_file_bytes(&first_slide.to_string_lossy(), "image/jpeg").await;
                }
            }
            serve_file_bytes(&path, &mime).await
        }
        Ok(Some((path, mime, _))) => serve_file_bytes(&path, &mime).await,
        _ => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Medya bulunamadı." })),
        )
            .into_response(),
    }
}

pub async fn preview_break_media_slide(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath((id, index)): AxumPath<(String, u32)>,
) -> Response {
    if index == 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state.db.get_break_media_file(&id).await {
        Ok(Some((path, _, _))) => {
            if let Some(parent) = Path::new(&path).parent() {
                let slide_path = parent.join("slides").join(format!("slide_{index:03}.jpg"));
                return serve_file_bytes(&slide_path.to_string_lossy(), "image/jpeg").await;
            }
            StatusCode::NOT_FOUND.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn agent_download_media(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }
    match state.db.get_break_media_file(&id).await {
        Ok(Some((path, mime, _))) => serve_file_bytes(&path, &mime).await,
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn agent_download_media_slide(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath((id, index)): AxumPath<(String, u32)>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }
    if index == 0 {
        return StatusCode::NOT_FOUND.into_response();
    }
    match state.db.get_break_media_file(&id).await {
        Ok(Some((path, _, _))) => {
            if let Some(parent) = Path::new(&path).parent() {
                let slide_path = parent.join("slides").join(format!("slide_{index:03}.jpg"));
                return serve_file_bytes(&slide_path.to_string_lossy(), "image/jpeg").await;
            }
            StatusCode::NOT_FOUND.into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

// ============================================================================
// Kayan Duyuru Bandı (Ticker)
// ============================================================================

#[derive(Debug, Deserialize)]
pub struct CreateTickerRequest {
    pub text: String,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub starts_at: Option<String>,
    #[serde(default)]
    pub ends_at: Option<String>,
    #[serde(default)]
    pub target_type: TargetType,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateTickerRequest {
    pub text: Option<String>,
    pub priority: Option<i32>,
    pub starts_at: Option<Option<String>>,
    pub ends_at: Option<Option<String>>,
    pub target_type: Option<TargetType>,
    pub target_id: Option<Option<String>>,
    pub enabled: Option<bool>,
}

pub async fn list_tickers(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    match state.db.list_ticker_items().await {
        Ok(list) => Json(list).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Kayan duyurular alınamadı: {e}") })),
        )
            .into_response(),
    }
}

pub async fn create_ticker(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateTickerRequest>,
) -> Response {
    let text = req.text.trim();
    if text.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Kayan duyuru metni boş olamaz." })),
        )
            .into_response();
    }
    if text.chars().count() > MAX_TICKER_CHARS {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!("Kayan duyuru en fazla {MAX_TICKER_CHARS} karakter olabilir.")
            })),
        )
            .into_response();
    }
    let target_id = if req.target_type == TargetType::All {
        None
    } else {
        clean_opt_str(req.target_id)
    };
    let starts_at = clean_opt_str(req.starts_at);
    let ends_at = clean_opt_str(req.ends_at);

    match state
        .db
        .create_ticker_item(
            text,
            req.priority,
            starts_at.as_deref(),
            ends_at.as_deref(),
            &req.target_type,
            target_id.as_deref(),
            req.enabled,
            &admin.0,
        )
        .await
    {
        Ok(item) => {
            state.sync_signage_to_all_agents().await;
            (StatusCode::CREATED, Json(item)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Kayan duyuru kaydedilemedi: {e}") })),
        )
            .into_response(),
    }
}

pub async fn update_ticker(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateTickerRequest>,
) -> Response {
    if let Some(ref t) = req.text {
        let trimmed = t.trim();
        if trimmed.is_empty() || trimmed.chars().count() > MAX_TICKER_CHARS {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Geçersiz kayan duyuru metni." })),
            )
                .into_response();
        }
    }
    let starts_ref = req
        .starts_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let ends_ref = req
        .ends_at
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));
    let target_id_ref = req
        .target_id
        .as_ref()
        .map(|opt| opt.as_deref().map(str::trim).filter(|s| !s.is_empty()));

    match state
        .db
        .update_ticker_item(
            &id,
            req.text.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            req.priority,
            starts_ref,
            ends_ref,
            req.target_type.as_ref(),
            target_id_ref,
            req.enabled,
        )
        .await
    {
        Ok(Some(item)) => {
            state.sync_signage_to_all_agents().await;
            Json(item).into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Kayan duyuru bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Güncelleme hatası: {e}") })),
        )
            .into_response(),
    }
}

pub async fn delete_ticker(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match state.db.delete_ticker_item(&id).await {
        Ok(true) => {
            state.sync_signage_to_all_agents().await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Kayan duyuru bulunamadı." })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("Silme hatası: {e}") })),
        )
            .into_response(),
    }
}

#[derive(Debug, Serialize)]
pub struct SeedScheduleResult {
    pub added: usize,
}

/// `POST /api/signage/schedules/seed-default` — Tipik Türk okulu 7 derslik teneffüs programını tek tıkla ekler.
pub async fn seed_default_schedules(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Response {
    let presets = [
        ("1. Teneffüs", "09:10", "09:20"),
        ("2. Teneffüs", "10:00", "10:10"),
        ("3. Teneffüs", "10:50", "11:00"),
        ("4. Teneffüs", "11:40", "11:50"),
        ("Öğle Arası", "12:30", "13:20"),
        ("5. Teneffüs", "14:00", "14:10"),
        ("6. Teneffüs", "14:50", "15:00"),
    ];
    let mut added = 0usize;
    for (label, start, end) in presets {
        if state
            .db
            .create_break_schedule(label, 31, start, end, &TargetType::All, None, true)
            .await
            .is_ok()
        {
            added += 1;
        }
    }
    state.sync_signage_to_all_agents().await;
    (StatusCode::CREATED, Json(SeedScheduleResult { added })).into_response()
}
