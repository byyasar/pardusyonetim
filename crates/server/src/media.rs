//! Ses kaydı anonsları ve tahta masaüstüne dosya gönderme uç noktaları.

use crate::auth::{constant_time_eq, extract_bearer_token, AuthenticatedAdmin};
use crate::state::{AppState, StoredAudioClip, StoredFileTransfer};
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use protocol::{FileTransferStatus, ServerToAgent, UiEvent};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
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

/// Kullanıcıdan gelen dosya adını güvenli tek bir dosya adına dönüştürür.
pub fn sanitize_file_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains("..") {
        return None;
    }
    // Hem Unix hem Windows yol ayraçlarını temizle
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty() || base == "." || base == ".." || base.contains("..") {
        return None;
    }
    // Kontrol karakterlerini ve Windows yasaklı karakterleri temizle
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .collect();
    let cleaned = cleaned.trim().trim_end_matches('.').to_string();
    if cleaned.is_empty() || cleaned.chars().count() > 180 {
        return None;
    }
    Some(cleaned)
}

fn parse_csv_board_ids(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in raw.split(',') {
        let id = part.trim();
        if !id.is_empty() && seen.insert(id.to_string()) {
            out.push(id.to_string());
        }
    }
    out
}

#[derive(Debug, Deserialize)]
pub struct UploadRecordingQuery {
    pub board_ids: String,
    #[serde(default = "default_true")]
    pub chime: bool,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub playback_mode: protocol::AudioPlaybackMode,
}

#[derive(Debug, Deserialize)]
pub struct ReplayRecordingRequest {
    pub board_ids: Vec<String>,
    #[serde(default = "default_true")]
    pub chime: bool,
    #[serde(default)]
    pub playback_mode: protocol::AudioPlaybackMode,
}

#[derive(Debug, Serialize)]
pub struct AudioClipSummary {
    pub id: String,
    pub name: String,
    pub size_bytes: usize,
    pub created_by: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
pub struct SendDesktopFileQuery {
    pub board_ids: String,
    pub file_name: String,
    #[serde(default = "default_true")]
    pub overwrite: bool,
}

fn default_true() -> bool {
    true
}

/// `POST /api/voice/recordings` — Tarayıcıdan kaydedilen WAV sesini saklar ve seçili tahtalarda çaldırır.
pub async fn upload_and_play_recording(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Query(query): Query<UploadRecordingQuery>,
    body: Bytes,
) -> Response {
    if body.len() < 44 || &body[0..4] != b"RIFF" || &body[8..12] != b"WAVE" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Geçersiz WAV ses kaydı formatı." })),
        )
            .into_response();
    }

    let board_ids = parse_csv_board_ids(&query.board_ids);
    if board_ids.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "En az bir hedef tahta seçilmelidir." })),
        )
            .into_response();
    }

    let clip_id = Uuid::new_v4().to_string();
    let sha256 = sha256_hex(&body);
    let size_bytes = body.len();
    let created_at = Utc::now().to_rfc3339();
    let name = query
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(80).collect::<String>())
        .unwrap_or_else(|| format!("Ses Kaydı ({})", Utc::now().format("%H:%M:%S")));

    let clip = StoredAudioClip {
        id: clip_id.clone(),
        name: name.clone(),
        sha256: sha256.clone(),
        size_bytes,
        created_by: admin.0.clone(),
        created_at: created_at.clone(),
        data: body,
    };
    state.store_audio_clip(clip).await;

    // Aktif canlı mikrofon anonsu varsa kes (preemption)
    let _ = state.stop_voice_session(None).await;

    let download_path = format!("/api/agent/clips/{clip_id}");
    let mut sent_boards = Vec::new();
    for board_id in &board_ids {
        let ok = state
            .send_to_agent(
                board_id,
                ServerToAgent::PlayAudioClip {
                    clip_id: clip_id.clone(),
                    download_path: download_path.clone(),
                    sha256: sha256.clone(),
                    chime: query.chime,
                    playback_mode: query.playback_mode,
                    title: Some(name.clone()),
                },
            )
            .await;
        if ok {
            sent_boards.push(board_id.clone());
        }
    }

    info!(
        %clip_id,
        admin = %admin.0,
        size_bytes,
        playback_mode = ?query.playback_mode,
        sent = sent_boards.len(),
        "Ses kaydı kaydedildi ve tahtalara gönderildi"
    );

    (
        StatusCode::CREATED,
        Json(json!({
            "clip": AudioClipSummary {
                id: clip_id,
                name,
                size_bytes,
                created_by: admin.0,
                created_at,
            },
            "sent_count": sent_boards.len(),
            "sent_boards": sent_boards,
        })),
    )
        .into_response()
}

/// `GET /api/voice/recordings` — Son ses kayıtlarını listeler.
pub async fn list_recordings(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Json<Vec<AudioClipSummary>> {
    let clips = state.list_audio_clips().await;
    let list = clips
        .into_iter()
        .map(|c| AudioClipSummary {
            id: c.id,
            name: c.name,
            size_bytes: c.size_bytes,
            created_by: c.created_by,
            created_at: c.created_at,
        })
        .collect();
    Json(list)
}

/// `POST /api/voice/recordings/{clip_id}/play` — Kayıtlı bir ses anonsunu seçili tahtalarda tekrar çaldırır.
pub async fn replay_recording(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(clip_id): AxumPath<String>,
    Json(req): Json<ReplayRecordingRequest>,
) -> Response {
    if req.board_ids.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "En az bir hedef tahta seçilmelidir." })),
        )
            .into_response();
    }

    let Some(clip) = state.get_audio_clip(&clip_id).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Ses kaydı bulunamadı." })),
        )
            .into_response();
    };

    let _ = state.stop_voice_session(None).await;
    let download_path = format!("/api/agent/clips/{clip_id}");
    let mut sent_boards = Vec::new();
    for board_id in &req.board_ids {
        let ok = state
            .send_to_agent(
                board_id,
                ServerToAgent::PlayAudioClip {
                    clip_id: clip.id.clone(),
                    download_path: download_path.clone(),
                    sha256: clip.sha256.clone(),
                    chime: req.chime,
                    playback_mode: req.playback_mode,
                    title: Some(clip.name.clone()),
                },
            )
            .await;
        if ok {
            sent_boards.push(board_id.clone());
        }
    }

    info!(
        %clip_id,
        admin = %admin.0,
        playback_mode = ?req.playback_mode,
        sent = sent_boards.len(),
        "Kayıtlı ses anonsu tekrar çaldırıldı"
    );

    (
        StatusCode::OK,
        Json(json!({
            "clip_id": clip_id,
            "sent_count": sent_boards.len(),
            "sent_boards": sent_boards,
        })),
    )
        .into_response()
}

/// `DELETE /api/voice/recordings/{clip_id}` — Kayıtlı bir ses kaydını listeden ve bellekten siler.
pub async fn delete_recording(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    AxumPath(clip_id): AxumPath<String>,
) -> Response {
    if state.delete_audio_clip(&clip_id).await {
        info!(%clip_id, admin = %admin.0, "Ses kaydı silindi");
        (StatusCode::OK, Json(json!({ "deleted": true, "clip_id": clip_id }))).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Ses kaydı bulunamadı." })),
        )
            .into_response()
    }
}

/// `GET /api/agent/clips/{clip_id}` — Tahta ajanının ses kaydını indirmesi için Bearer korumalı uç nokta.
pub async fn download_audio_clip(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath(clip_id): AxumPath<String>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }

    let Some(clip) = state.get_audio_clip(&clip_id).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Ses kaydı bulunamadı." })),
        )
            .into_response();
    };

    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "audio/wav")],
        clip.data,
    )
        .into_response()
}

/// `POST /api/files/send` — Seçilen dosyayı sunucuda geçici saklar ve seçili tahtaların masaüstüne gönderir.
pub async fn send_desktop_file(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Query(query): Query<SendDesktopFileQuery>,
    body: Bytes,
) -> Response {
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Boş dosya gönderilemez." })),
        )
            .into_response();
    }

    let Some(safe_name) = sanitize_file_name(&query.file_name) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Geçersiz dosya adı." })),
        )
            .into_response();
    };

    let board_ids = parse_csv_board_ids(&query.board_ids);
    if board_ids.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "En az bir hedef tahta seçilmelidir." })),
        )
            .into_response();
    }

    let transfer_id = Uuid::new_v4().to_string();
    let sha256 = sha256_hex(&body);
    let size_bytes = body.len();

    let uploads_dir = PathBuf::from("uploads").join("files");
    if let Err(err) = tokio::fs::create_dir_all(&uploads_dir).await {
        warn!("uploads/files dizini oluşturulamadı: {err}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Sunucu geçici dosya dizini oluşturulamadı." })),
        )
            .into_response();
    }

    let disk_path = uploads_dir.join(format!("{transfer_id}-{safe_name}"));
    if let Err(err) = tokio::fs::write(&disk_path, &body).await {
        warn!("Dosya diske yazılamadı: {err}");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": "Dosya sunucuya kaydedilemedi." })),
        )
            .into_response();
    }

    let transfer = StoredFileTransfer {
        transfer_id: transfer_id.clone(),
        file_name: safe_name.clone(),
        sha256: sha256.clone(),
        size_bytes,
        path: disk_path,
        created_by: admin.0.clone(),
        created_at: Utc::now().to_rfc3339(),
    };
    state.store_file_transfer(transfer).await;

    let download_path = format!("/api/agent/files/{transfer_id}");
    let mut sent_boards = Vec::new();
    let mut offline_boards = Vec::new();

    for board_id in &board_ids {
        let sent = state
            .send_to_agent(
                board_id,
                ServerToAgent::SaveDesktopFile {
                    transfer_id: transfer_id.clone(),
                    file_name: safe_name.clone(),
                    download_path: download_path.clone(),
                    sha256: sha256.clone(),
                    overwrite: query.overwrite,
                },
            )
            .await;
        if sent {
            sent_boards.push(board_id.clone());
        } else {
            offline_boards.push(board_id.clone());
            let board_name = state
                .db
                .get_board(board_id)
                .await
                .ok()
                .flatten()
                .map(|b| b.name)
                .unwrap_or_else(|| board_id.clone());
            state.broadcast_ui(UiEvent::FileTransferUpdated(FileTransferStatus {
                transfer_id: transfer_id.clone(),
                board_id: board_id.clone(),
                board_name,
                file_name: safe_name.clone(),
                ok: false,
                saved_path: None,
                error: Some("Tahta çevrimdışı".to_string()),
                updated_at: Utc::now().to_rfc3339(),
            }));
        }
    }

    info!(
        %transfer_id,
        file_name = %safe_name,
        size_bytes,
        sent = sent_boards.len(),
        offline = offline_boards.len(),
        admin = %admin.0,
        "Masaüstü dosyası dağıtıma alındı"
    );

    (
        StatusCode::CREATED,
        Json(json!({
            "transfer_id": transfer_id,
            "file_name": safe_name,
            "size_bytes": size_bytes,
            "sent_count": sent_boards.len(),
            "sent_boards": sent_boards,
            "offline_boards": offline_boards,
        })),
    )
        .into_response()
}

/// `GET /api/agent/files/{transfer_id}` — Tahta ajanının masaüstü dosyasını indirmesi için Bearer korumalı uç nokta.
pub async fn download_desktop_file(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath(transfer_id): AxumPath<String>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }

    let Some((file_name, path)) = state.get_file_transfer_info(&transfer_id).await else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Dosya aktarımı bulunamadı." })),
        )
            .into_response();
    };

    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Dosya diskte bulunamadı." })),
            )
                .into_response();
        }
    };

    let disposition = format!(
        "attachment; filename=\"{}\"",
        Path::new(&file_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("dosya")
    );

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_file_name() {
        assert_eq!(
            sanitize_file_name("ders-programi.pdf").as_deref(),
            Some("ders-programi.pdf")
        );
        assert_eq!(
            sanitize_file_name("C:\\Users\\test\\sunum.pptx").as_deref(),
            Some("sunum.pptx")
        );
        assert_eq!(sanitize_file_name("../../etc/passwd"), None);
        assert_eq!(sanitize_file_name("   "), None);
        assert_eq!(
            sanitize_file_name("notlar:2026*.txt").as_deref(),
            Some("notlar2026.txt")
        );
    }
}
