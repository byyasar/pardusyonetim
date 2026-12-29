//! Yönetici oturum çerezi doğrulaması ve Bearer token yardımcıları.

use crate::state::AppState;
use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Yönetici oturum çerezinin sabit adı.
pub const SESSION_COOKIE_NAME: &str = "etap_mys_session";
/// Yönetici oturumu geçerlilik süresi (24 saat).
const SESSION_TTL_HOURS: i64 = 24;

#[derive(Debug, Clone)]
struct SessionEntry {
    username: String,
    created_at: DateTime<Utc>,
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

    fn is_expired(entry: &SessionEntry, now: DateTime<Utc>) -> bool {
        now.signed_duration_since(entry.created_at) >= Duration::hours(SESSION_TTL_HOURS)
    }

    /// Yeni bir oturum token'ı oluşturur, süresi dolmuş oturumları temizler ve belleğe kaydeder.
    pub async fn create_session(&self, username: &str) -> String {
        let now = Utc::now();
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let entry = SessionEntry {
            username: username.to_string(),
            created_at: now,
        };
        let mut sessions = self.sessions.write().await;
        sessions.retain(|_, existing| !Self::is_expired(existing, now));
        sessions.insert(token.clone(), entry);
        token
    }

    /// Oturum token'ı geçerliyse kullanıcı adını döndürür; süresi dolmuşsa bellekten siler.
    pub async fn validate_session(&self, token: &str) -> Option<String> {
        let now = Utc::now();
        let expired = {
            let sessions = self.sessions.read().await;
            match sessions.get(token) {
                Some(entry) if !Self::is_expired(entry, now) => {
                    return Some(entry.username.clone());
                }
                Some(_) => true,
                None => false,
            }
        };
        if expired {
            self.sessions.write().await.remove(token);
        }
        None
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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[tokio::test]
    async fn test_session_store_ttl_expiration_and_cleanup() {
        let store = SessionStore::new();
        let valid_token = store.create_session("admin").await;
        assert_eq!(
            store.validate_session(&valid_token).await.as_deref(),
            Some("admin")
        );

        // 25 saat öncesine ait süresi dolmuş oturum ekle
        let expired_token = "expired-token-1".to_string();
        let expired_token_2 = "expired-token-2".to_string();
        let expired_time = Utc::now() - Duration::hours(25);
        {
            let mut map = store.sessions.write().await;
            map.insert(
                expired_token.clone(),
                SessionEntry {
                    username: "admin".to_string(),
                    created_at: expired_time,
                },
            );
            map.insert(
                expired_token_2.clone(),
                SessionEntry {
                    username: "admin".to_string(),
                    created_at: expired_time,
                },
            );
        }

        // validate_session süresi dolanı reddetmeli ve bellekten silmeli
        assert_eq!(store.validate_session(&expired_token).await, None);
        assert!(
            !store.sessions.read().await.contains_key(&expired_token),
            "süresi dolmuş oturum validate sırasında silinmeli"
        );

        // create_session çağrısı kalan süresi dolmuş oturumları temizlemeli
        let _new_token = store.create_session("admin").await;
        assert!(
            !store.sessions.read().await.contains_key(&expired_token_2),
            "süresi dolmuş oturum create_session sırasında temizlenmeli"
        );
        assert_eq!(
            store.validate_session(&valid_token).await.as_deref(),
            Some("admin")
        );
    }
}
