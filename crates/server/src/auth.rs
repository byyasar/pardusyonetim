//! Yönetici oturum çerezi doğrulaması ve Bearer token yardımcıları.

use crate::state::AppState;
use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Yönetici oturum çerezinin sabit adı.
pub const SESSION_COOKIE_NAME: &str = "etap_mys_session";

#[derive(Debug, Clone)]
struct SessionEntry {
    username: String,
    _created_at: DateTime<Utc>,
}

/// Bellek içi yönetici oturum deposu.
#[derive(Debug, Default)]
pub struct SessionStore {
    sessions: RwLock<HashMap<String, SessionEntry>>,
}

impl SessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Yeni bir oturum token'ı oluşturur ve belleğe kaydeder.
    pub async fn create_session(&self, username: &str) -> String {
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let entry = SessionEntry {
            username: username.to_string(),
            _created_at: Utc::now(),
        };
        self.sessions.write().await.insert(token.clone(), entry);
        token
    }

    /// Oturum token'ı geçerliyse kullanıcı adını döndürür.
    pub async fn validate_session(&self, token: &str) -> Option<String> {
        self.sessions
            .read()
            .await
            .get(token)
            .map(|entry| entry.username.clone())
    }

    /// Oturumu bellekten siler.
    pub async fn remove_session(&self, token: &str) {
        self.sessions.write().await.remove(token);
    }
}

/// İki bayt dizisini sabit zamanlı olarak karşılaştırır.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `Cookie` başlıklarından `etap_mys_session` değerini çıkarır.
pub fn extract_session_token(headers: &HeaderMap) -> Option<String> {
    for header_val in headers.get_all(COOKIE) {
        let Ok(raw) = header_val.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((name, value)) = trimmed.split_once('=') {
                if name.trim() == SESSION_COOKIE_NAME {
                    let val = value.trim();
                    if !val.is_empty() {
                        return Some(val.to_string());
                    }
                }
            }
        }
    }
    None
}

/// `Authorization: Bearer <token>` başlığından token'ı çıkarır.
pub fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let rest = raw.strip_prefix("Bearer ")?;
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

/// Oturum başlatma `Set-Cookie` başlık değerini oluşturur.
pub fn build_session_cookie_header(token: &str, secure: bool) -> String {
    if secure {
        format!("{SESSION_COOKIE_NAME}={token}; HttpOnly; Path=/; SameSite=Lax; Secure")
    } else {
        format!("{SESSION_COOKIE_NAME}={token}; HttpOnly; Path=/; SameSite=Lax")
    }
}

/// Oturum sonlandırma `Set-Cookie` başlık değerini oluşturur.
pub fn build_clear_session_cookie_header(secure: bool) -> String {
    if secure {
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; Path=/; SameSite=Lax; Max-Age=0; Secure")
    } else {
        format!("{SESSION_COOKIE_NAME}=; HttpOnly; Path=/; SameSite=Lax; Max-Age=0")
    }
}

/// Korumalı REST uç noktaları için doğrulanmış yönetici çıkarıcısı (extractor).
#[derive(Debug, Clone)]
pub struct AuthenticatedAdmin(pub String);

impl FromRequestParts<Arc<AppState>> for AuthenticatedAdmin {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(token) = extract_session_token(&parts.headers) {
            if let Some(username) = state.sessions.validate_session(&token).await {
                return Ok(AuthenticatedAdmin(username));
            }
        }

        Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Oturum açmanız gerekiyor." })),
        )
            .into_response())
    }
}
