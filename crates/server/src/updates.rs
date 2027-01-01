//! İstemci ajanları için OTA güncelleme kontrolü ve indirme uç noktaları.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use protocol::UpdateCheckResponse;
use serde::Deserialize;

use crate::auth::{constant_time_eq, extract_bearer_token};
use crate::state::AppState;

fn verify_agent_token(headers: &HeaderMap, expected: &str) -> bool {
    extract_bearer_token(headers)
        .map(|provided| constant_time_eq(provided.as_bytes(), expected.as_bytes()))
        .unwrap_or(false)
}

#[derive(Debug, Deserialize)]
pub struct UpdateCheckQuery {
    pub platform: String,
}

#[derive(Debug, Deserialize)]
struct ManifestEntry {
    version: String,
    file: String,
    sha256: String,
    #[serde(default)]
    notes: Option<String>,
}

fn is_valid_platform(platform: &str) -> bool {
    !platform.is_empty()
        && platform.len() <= 40
        && platform
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn is_safe_filename(file: &str) -> bool {
    !file.is_empty()
        && !file.contains("..")
        && !file.contains('/')
        && !file.contains('\\')
        && Path::new(file).file_name().and_then(|n| n.to_str()) == Some(file)
}

async fn load_manifest_entry(
    updates_dir: &Path,
    platform: &str,
) -> Result<Option<ManifestEntry>, StatusCode> {
    let manifest_path = updates_dir.join("manifest.json");
    let raw = match tokio::fs::read_to_string(&manifest_path).await {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(StatusCode::INTERNAL_SERVER_ERROR),
    };

    let map: HashMap<String, ManifestEntry> =
        serde_json::from_str(&raw).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(map.into_iter().find(|(k, _)| k == platform).map(|(_, v)| v))
}

/// `GET /api/agent/update/check?platform=windows-x86_64|linux-amd64`
pub async fn check_update(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Query(query): Query<UpdateCheckQuery>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }

    if !is_valid_platform(&query.platform) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Geçersiz platform adı." })),
        )
            .into_response();
    }

    let entry = match load_manifest_entry(&state.config.updates_dir, &query.platform).await {
        Ok(Some(entry)) => entry,
        Ok(None) => return StatusCode::NO_CONTENT.into_response(),
        Err(code) => return code.into_response(),
    };

    if !is_safe_filename(&entry.file) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let file_path = state.config.updates_dir.join(&entry.file);
    if !file_path.is_file() {
        return StatusCode::NO_CONTENT.into_response();
    }

    let resp = UpdateCheckResponse {
        latest_version: entry.version,
        download_path: format!("/api/agent/update/download/{}", query.platform),
        file_name: entry.file,
        sha256: entry.sha256,
        notes: entry.notes,
    };

    (StatusCode::OK, Json(resp)).into_response()
}

/// `GET /api/agent/update/download/{platform}`
pub async fn download_update(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    AxumPath(platform): AxumPath<String>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "Geçersiz ajan belirteci." })),
        )
            .into_response();
    }

    if !is_valid_platform(&platform) {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let entry = match load_manifest_entry(&state.config.updates_dir, &platform).await {
        Ok(Some(entry)) => entry,
        Ok(None) => return StatusCode::NOT_FOUND.into_response(),
        Err(code) => return code.into_response(),
    };

    if !is_safe_filename(&entry.file) {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let file_path = state.config.updates_dir.join(&entry.file);
    let bytes = match tokio::fs::read(&file_path).await {
        Ok(bytes) => bytes,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };

    let disposition = format!("attachment; filename=\"{}\"", entry.file);
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (
                header::HeaderName::from_static("x-content-type-options"),
                "nosniff".to_string(),
            ),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
pub struct VerifyAdminPasswordRequest {
    pub password: String,
}

/// `POST /api/agent/verify-admin-password`
/// Tahta ajanından çıkış yapılmak istendiğinde yönetici parolasını sunucuda doğrular.
pub async fn verify_admin_password(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    Json(req): Json<VerifyAdminPasswordRequest>,
) -> Response {
    if !verify_agent_token(&headers, &state.config.agent_token) {
        tracing::warn!("verify-admin-password reddedildi: AGENT_TOKEN eşleşmiyor");
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "valid": false, "error": "Geçersiz ajan belirteci (AGENT_TOKEN eşleşmiyor)." })),
        )
            .into_response();
    }

    if constant_time_eq(req.password.as_bytes(), state.config.admin_password.as_bytes()) {
        (StatusCode::OK, Json(serde_json::json!({ "valid": true }))).into_response()
    } else {
        tracing::warn!("verify-admin-password reddedildi: yönetici parolası hatalı");
        (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "valid": false, "error": "Yönetici parolası hatalı." })),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_platform_and_filename_validation() {
        assert!(is_valid_platform("windows-x86_64"));
        assert!(is_valid_platform("linux-amd64"));
        assert!(!is_valid_platform("../etc"));
        assert!(!is_valid_platform("Windows"));

        assert!(is_safe_filename("etap-mys-agent_0.1.1_amd64.deb"));
        assert!(!is_safe_filename("../secret.deb"));
        assert!(!is_safe_filename("sub/file.zip"));
        assert!(!is_safe_filename("a\\b.zip"));
    }
}
