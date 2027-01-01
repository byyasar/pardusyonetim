//! Yönetici REST API uç noktaları ve CSV dışa aktarım işleyicisi.

use crate::auth::{
    build_clear_session_cookie_header, build_session_cookie_header, constant_time_eq,
    extract_session_token, AuthenticatedAdmin,
};
use crate::db::DbError;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use protocol::{
    validate_announcement_body, validate_quick_replies, AnnouncementSummary, BoardGroup,
    BoardSummary, DeliveryRecord, DeliveryStatus, ProtocolError, ReplyType, ServerToAgent, UiEvent,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::sync::Arc;
use tracing::error;

const MAX_BOARD_NAME_CHARS: usize = 100;

/// REST API hata türleri.
#[derive(Debug)]
pub enum ApiError {
    Unauthorized(String),
    BadRequest(String),
    NotFound(String),
    Internal(String),
}

impl From<DbError> for ApiError {
    fn from(err: DbError) -> Self {
        error!("Veritabanı hatası: {err}");
        ApiError::Internal("Sunucu veritabanı hatası oluştu.".to_string())
    }
}

impl From<ProtocolError> for ApiError {
    fn from(err: ProtocolError) -> Self {
        ApiError::BadRequest(err.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            ApiError::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, msg),
            ApiError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            ApiError::NotFound(msg) => (StatusCode::NOT_FOUND, msg),
            ApiError::Internal(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg),
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct UserResponse {
    pub username: String,
    pub server_ip: Option<String>,
    pub server_port: u16,
}

fn detect_local_ipv4() -> Option<String> {
    for probe in ["8.8.8.8:80", "192.168.1.1:80", "10.0.0.1:80"] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(probe).is_ok() {
                if let Ok(local) = sock.local_addr() {
                    let ip = local.ip();
                    if !ip.is_loopback() && !ip.is_unspecified() {
                        return Some(ip.to_string());
                    }
                }
            }
        }
    }
    None
}

fn extract_bind_port(bind_addr: &str) -> u16 {
    bind_addr
        .rsplit_once(':')
        .and_then(|(_, p)| p.parse::<u16>().ok())
        .unwrap_or(8080)
}

#[derive(Debug, Deserialize)]
pub struct RenameBoardRequest {
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateBoardNetworkRequest {
    pub mac_address: Option<String>,
    pub broadcast_ip: Option<String>,
    pub subnet_cidr: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ListAnnouncementsQuery {
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct CreateAnnouncementRequest {
    pub board_ids: Vec<String>,
    pub body: String,
    pub reply_type: ReplyType,
    pub important: bool,
    pub quick_replies: Option<Vec<String>>,
    /// Gösterim süresi (saniye). `Some(0)` = süresiz, `None` = cevap türüne göre varsayılan (30 / 300 sn).
    pub timeout_secs: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct AnnouncementDetailResponse {
    pub announcement: AnnouncementSummary,
    pub deliveries: Vec<DeliveryRecord>,
}

#[derive(Debug, Serialize)]
pub struct RetryResponse {
    pub retried: Vec<DeliveryRecord>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateQuickRepliesRequest {
    pub quick_replies: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertGroupRequest {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetBoardGroupRequest {
    pub group_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AssignBoardsGroupRequest {
    pub board_ids: Vec<String>,
    pub group_id: Option<String>,
}

fn sanitize_group_color(color: Option<&str>) -> String {
    let raw = color.unwrap_or("#2563eb").trim();
    if raw.len() == 7
        && raw.starts_with('#')
        && raw[1..].chars().all(|c| c.is_ascii_hexdigit())
    {
        raw.to_ascii_lowercase()
    } else {
        "#2563eb".to_string()
    }
}

fn validate_group_name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::BadRequest("Grup adı boş olamaz.".to_string()));
    }
    if trimmed.chars().count() > 60 {
        return Err(ApiError::BadRequest(
            "Grup adı en fazla 60 karakter olabilir.".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// `POST /api/login`
pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    let user_ok = constant_time_eq(req.username.as_bytes(), state.config.admin_user.as_bytes());
    let pass_ok = constant_time_eq(
        req.password.as_bytes(),
        state.config.admin_password.as_bytes(),
    );

    if !(user_ok && pass_ok) {
        return Err(ApiError::Unauthorized(
            "Kullanıcı adı veya şifre hatalı.".to_string(),
        ));
    }

    let token = state.sessions.create_session(&state.config.admin_user).await;
    let cookie = build_session_cookie_header(&token, state.config.cookie_secure);
    let cookie_val = HeaderValue::from_str(&cookie)
        .map_err(|_| ApiError::Internal("Oturum çerezi oluşturulamadı.".to_string()))?;

    let mut headers = HeaderMap::new();
    headers.insert(SET_COOKIE, cookie_val);

    Ok((
        StatusCode::OK,
        headers,
        Json(UserResponse {
            username: state.config.admin_user.clone(),
            server_ip: detect_local_ipv4(),
            server_port: extract_bind_port(&state.config.bind_addr),
        }),
    )
        .into_response())
}

/// `POST /api/logout`
pub async fn logout(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(token) = extract_session_token(&headers) {
        state.sessions.remove_session(&token).await;
    }

    let clear_cookie = build_clear_session_cookie_header(state.config.cookie_secure);
    let cookie_val = HeaderValue::from_str(&clear_cookie)
        .map_err(|_| ApiError::Internal("Çerez temizleme başlığı oluşturulamadı.".to_string()))?;

    let mut resp_headers = HeaderMap::new();
    resp_headers.insert(SET_COOKIE, cookie_val);

    Ok((StatusCode::OK, resp_headers, Json(json!({ "ok": true }))).into_response())
}

/// `GET /api/me`
pub async fn me(
    AuthenticatedAdmin(username): AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Json<UserResponse> {
    Json(UserResponse {
        username,
        server_ip: detect_local_ipv4(),
        server_port: extract_bind_port(&state.config.bind_addr),
    })
}

/// `GET /api/boards`
pub async fn list_boards(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<BoardSummary>>, ApiError> {
    let boards = state.db.list_boards().await?;
    Ok(Json(boards))
}

/// `PATCH /api/boards/{id}`
pub async fn rename_board(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<RenameBoardRequest>,
) -> Result<Json<BoardSummary>, ApiError> {
    let trimmed = req.name.trim();
    if trimmed.is_empty() {
        return Err(ApiError::BadRequest("Tahta adı boş olamaz.".to_string()));
    }
    if trimmed.chars().count() > MAX_BOARD_NAME_CHARS {
        return Err(ApiError::BadRequest(format!(
            "Tahta adı en fazla {MAX_BOARD_NAME_CHARS} karakter olabilir."
        )));
    }

    let updated = state
        .db
        .rename_board(&id, trimmed)
        .await?
        .ok_or_else(|| ApiError::NotFound("Tahta bulunamadı.".to_string()))?;

    state.broadcast_ui(UiEvent::BoardUpdated(updated.clone()));
    Ok(Json(updated))
}

/// `PATCH /api/boards/{id}/network`
pub async fn update_board_network(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<UpdateBoardNetworkRequest>,
) -> Result<Json<BoardSummary>, ApiError> {
    let mac_address = match req.mac_address.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => Some(protocol::normalize_mac_address(raw)?),
    };

    let broadcast_ip = match req.broadcast_ip.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            raw.parse::<std::net::Ipv4Addr>().map_err(|_| {
                ApiError::BadRequest(format!("Geçersiz broadcast IPv4 adresi: {raw}"))
            })?;
            Some(raw.to_string())
        }
    };

    let subnet_cidr = match req.subnet_cidr.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => {
            if raw.chars().count() > 32 {
                return Err(ApiError::BadRequest(
                    "Alt ağ (CIDR) bilgisi çok uzun.".to_string(),
                ));
            }
            Some(raw.to_string())
        }
    };

    let updated = state
        .db
        .update_board_network(
            &id,
            mac_address.as_deref(),
            broadcast_ip.as_deref(),
            subnet_cidr.as_deref(),
        )
        .await?
        .ok_or_else(|| ApiError::NotFound("Tahta bulunamadı.".to_string()))?;

    state.broadcast_ui(UiEvent::BoardUpdated(updated.clone()));
    Ok(Json(updated))
}

/// `DELETE /api/boards/{id}`
pub async fn delete_board(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let deleted = state.db.delete_board(&id).await?;
    if !deleted {
        return Err(ApiError::NotFound("Tahta bulunamadı.".to_string()));
    }

    state.disconnect_agent(&id).await;
    Ok(Json(json!({ "ok": true })))
}

/// `GET /api/groups`
pub async fn list_groups(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<BoardGroup>>, ApiError> {
    let groups = state.db.list_groups().await?;
    Ok(Json(groups))
}

/// `POST /api/groups`
pub async fn create_group(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpsertGroupRequest>,
) -> Result<(StatusCode, Json<BoardGroup>), ApiError> {
    let name = validate_group_name(&req.name)?;
    let color = sanitize_group_color(req.color.as_deref());

    let created = state.db.create_group(&name, &color).await.map_err(|err| {
        if err.to_string().contains("UNIQUE") {
            ApiError::BadRequest("Bu isimde bir grup zaten mevcut.".to_string())
        } else {
            ApiError::from(err)
        }
    })?;

    if let Ok(all) = state.db.list_groups().await {
        state.broadcast_ui(UiEvent::GroupsUpdated(all));
    }
    Ok((StatusCode::CREATED, Json(created)))
}

/// `PATCH /api/groups/{id}`
pub async fn update_group(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<UpsertGroupRequest>,
) -> Result<Json<BoardGroup>, ApiError> {
    let name = validate_group_name(&req.name)?;
    let color = sanitize_group_color(req.color.as_deref());

    let updated = state
        .db
        .update_group(&id, &name, &color)
        .await
        .map_err(|err| {
            if err.to_string().contains("UNIQUE") {
                ApiError::BadRequest("Bu isimde bir grup zaten mevcut.".to_string())
            } else {
                ApiError::from(err)
            }
        })?
        .ok_or_else(|| ApiError::NotFound("Grup bulunamadı.".to_string()))?;

    if let Ok(all) = state.db.list_groups().await {
        state.broadcast_ui(UiEvent::GroupsUpdated(all));
    }
    if let Ok(board_ids) = state.db.list_board_ids_in_group(&id).await {
        for bid in board_ids {
            if let Ok(Some(board)) = state.db.get_board(&bid).await {
                state.broadcast_ui(UiEvent::BoardUpdated(board));
            }
        }
    }
    Ok(Json(updated))
}

/// `DELETE /api/groups/{id}`
pub async fn delete_group(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let affected = state
        .db
        .delete_group(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Grup bulunamadı.".to_string()))?;

    if let Ok(all) = state.db.list_groups().await {
        state.broadcast_ui(UiEvent::GroupsUpdated(all));
    }
    for bid in affected {
        if let Ok(Some(board)) = state.db.get_board(&bid).await {
            state.broadcast_ui(UiEvent::BoardUpdated(board));
        }
    }
    Ok(Json(json!({ "ok": true })))
}

/// `PATCH /api/boards/{id}/group`
pub async fn set_board_group(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<SetBoardGroupRequest>,
) -> Result<Json<BoardSummary>, ApiError> {
    let group_id = req
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let updated = state
        .db
        .set_board_group(&id, group_id)
        .await
        .map_err(|err| {
            if err.to_string().contains("FOREIGN KEY") {
                ApiError::BadRequest("Seçilen grup bulunamadı.".to_string())
            } else {
                ApiError::from(err)
            }
        })?
        .ok_or_else(|| ApiError::NotFound("Tahta bulunamadı.".to_string()))?;

    state.broadcast_ui(UiEvent::BoardUpdated(updated.clone()));
    Ok(Json(updated))
}

/// `POST /api/boards/assign-group`
pub async fn assign_boards_group(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<AssignBoardsGroupRequest>,
) -> Result<Json<Vec<BoardSummary>>, ApiError> {
    if req.board_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "En az bir tahta seçilmelidir.".to_string(),
        ));
    }
    let group_id = req
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let updated = state
        .db
        .assign_boards_to_group(&req.board_ids, group_id)
        .await
        .map_err(|err| {
            if err.to_string().contains("FOREIGN KEY") {
                ApiError::BadRequest("Seçilen grup bulunamadı.".to_string())
            } else {
                ApiError::from(err)
            }
        })?;

    for board in &updated {
        state.broadcast_ui(UiEvent::BoardUpdated(board.clone()));
    }
    Ok(Json(updated))
}

/// `GET /api/announcements`
pub async fn list_announcements(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Query(query): Query<ListAnnouncementsQuery>,
) -> Result<Json<Vec<AnnouncementSummary>>, ApiError> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let announcements = state.db.list_announcements(limit).await?;
    Ok(Json(announcements))
}

/// `POST /api/announcements`
pub async fn create_announcement(
    AuthenticatedAdmin(admin_user): AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateAnnouncementRequest>,
) -> Result<(StatusCode, Json<AnnouncementDetailResponse>), ApiError> {
    let mut seen = HashSet::new();
    let unique_board_ids: Vec<String> = req
        .board_ids
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && seen.insert(s.clone()))
        .collect();

    if unique_board_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "En az bir hedef tahta seçilmelidir.".to_string(),
        ));
    }

    let validated_body = validate_announcement_body(&req.body)?;

    let quick_replies = match req.reply_type {
        ReplyType::FreeText => match req.quick_replies {
            Some(custom) => validate_quick_replies(&custom)?,
            None => state.db.get_quick_replies().await?,
        },
        ReplyType::AckOnly | ReplyType::YesNo => Vec::new(),
    };

    let timeout_secs = match req.timeout_secs {
        Some(0) => 0,
        Some(secs) if secs <= 3600 => secs,
        Some(_) => {
            return Err(ApiError::BadRequest(
                "Gösterim süresi en fazla 3600 saniye olabilir (süresiz için 0 gönderin)."
                    .to_string(),
            ));
        }
        None => req.reply_type.default_timeout_secs(),
    };

    let mut targets = Vec::with_capacity(unique_board_ids.len());
    for board_id in &unique_board_ids {
        let online = state.is_board_online(board_id).await;
        targets.push((board_id.clone(), online));
    }

    let (announcement, mut deliveries) = state
        .db
        .create_announcement_with_timeout(
            &validated_body,
            req.reply_type,
            req.important,
            &quick_replies,
            timeout_secs,
            &admin_user,
            &targets,
        )
        .await?;

    let timeout_secs = announcement.timeout_secs;
    for (board_id, is_online) in &targets {
        if *is_online {
            let sent = state
                .send_to_agent(
                    board_id,
                    ServerToAgent::ShowAnnouncement {
                        announcement_id: announcement.id.clone(),
                        body: announcement.body.clone(),
                        reply_type: announcement.reply_type,
                        important: announcement.important,
                        quick_replies: announcement.quick_replies.clone(),
                        timeout_secs,
                    },
                )
                .await;
            if !sent {
                let now = Utc::now().to_rfc3339();
                if let Ok(Some(updated)) = state
                    .db
                    .update_delivery_result(
                        &announcement.id,
                        board_id,
                        DeliveryStatus::Unreachable,
                        None,
                        None,
                        &now,
                    )
                    .await
                {
                    if let Some(d) = deliveries.iter_mut().find(|d| d.board_id == *board_id) {
                        *d = updated.clone();
                    }
                    state.broadcast_ui(UiEvent::DeliveryUpdated(updated));
                }
            }
        }
    }

    state.broadcast_ui(UiEvent::AnnouncementCreated(announcement.clone()));

    Ok((
        StatusCode::CREATED,
        Json(AnnouncementDetailResponse {
            announcement,
            deliveries,
        }),
    ))
}

/// `GET /api/announcements/{id}`
pub async fn get_announcement(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<AnnouncementDetailResponse>, ApiError> {
    let (announcement, deliveries) = state
        .db
        .get_announcement_with_deliveries(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Duyuru bulunamadı.".to_string()))?;

    Ok(Json(AnnouncementDetailResponse {
        announcement,
        deliveries,
    }))
}

/// `DELETE /api/announcements/{id}`
pub async fn delete_announcement(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let deleted = state.db.delete_announcement(&id).await?;
    if !deleted {
        return Err(ApiError::NotFound("Duyuru bulunamadı.".to_string()));
    }
    state.broadcast_ui(UiEvent::AnnouncementDeleted { id });
    Ok(Json(json!({ "ok": true })))
}

/// `POST /api/announcements/{id}/retry`
pub async fn retry_announcement(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<RetryResponse>, ApiError> {
    let (announcement, _) = state
        .db
        .get_announcement_with_deliveries(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Duyuru bulunamadı.".to_string()))?;

    let online_ids = state.online_board_ids().await;
    let mut retried = state
        .db
        .mark_unreachable_for_retry(&id, &online_ids)
        .await?;

    let timeout_secs = announcement.timeout_secs;
    for delivery in &mut retried {
        let sent = state
            .send_to_agent(
                &delivery.board_id,
                ServerToAgent::ShowAnnouncement {
                    announcement_id: announcement.id.clone(),
                    body: announcement.body.clone(),
                    reply_type: announcement.reply_type,
                    important: announcement.important,
                    quick_replies: announcement.quick_replies.clone(),
                    timeout_secs,
                },
            )
            .await;
        if sent {
            state.broadcast_ui(UiEvent::DeliveryUpdated(delivery.clone()));
        } else {
            let now = Utc::now().to_rfc3339();
            if let Ok(Some(updated)) = state
                .db
                .update_delivery_result(
                    &announcement.id,
                    &delivery.board_id,
                    DeliveryStatus::Unreachable,
                    None,
                    None,
                    &now,
                )
                .await
            {
                *delivery = updated.clone();
                state.broadcast_ui(UiEvent::DeliveryUpdated(updated));
            }
        }
    }

    Ok(Json(RetryResponse { retried }))
}

/// `GET /api/announcements/{id}/export.csv`
pub async fn export_announcement_csv(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let (announcement, deliveries) = state
        .db
        .get_announcement_with_deliveries(&id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Duyuru bulunamadı.".to_string()))?;

    let mut csv = String::from("\u{FEFF}Sınıf,Öğretmen,Durum,Cevap,Zaman\r\n");
    for d in &deliveries {
        let fields = [
            csv_escape(&d.board_name_snapshot),
            csv_escape(d.teacher_name.as_deref().unwrap_or("")),
            csv_escape(d.status.label_tr()),
            csv_escape(d.reply_text.as_deref().unwrap_or("")),
            csv_escape(&d.updated_at),
        ];
        csv.push_str(&fields.join(","));
        csv.push_str("\r\n");
    }

    let safe_id: String = announcement
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let disposition = format!("attachment; filename=\"duyuru-{safe_id}.csv\"");

    let mut headers = HeaderMap::new();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .map_err(|_| ApiError::Internal("CSV başlığı oluşturulamadı.".to_string()))?,
    );

    Ok((StatusCode::OK, headers, csv).into_response())
}

/// RFC 4180 kurallarına göre CSV hücresini kaçışlar ve formül enjeksiyonunu engeller.
pub fn csv_escape(field: &str) -> String {
    let neutralized = if field.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{field}")
    } else {
        field.to_string()
    };
    if neutralized.contains([',', '"', '\r', '\n']) {
        let escaped = neutralized.replace('"', "\"\"");
        format!("\"{escaped}\"")
    } else {
        neutralized
    }
}

/// `GET /api/messages/recent`
pub async fn recent_messages(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<String>>, ApiError> {
    let messages = state.db.list_recent_unique_messages(10).await?;
    Ok(Json(messages))
}

/// `GET /api/settings/quick-replies`
pub async fn get_quick_replies(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<String>>, ApiError> {
    let replies = state.db.get_quick_replies().await?;
    Ok(Json(replies))
}

/// `PUT /api/settings/quick-replies`
pub async fn update_quick_replies(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Json(req): Json<UpdateQuickRepliesRequest>,
) -> Result<Json<Vec<String>>, ApiError> {
    let validated = validate_quick_replies(&req.quick_replies)?;
    let saved = state.db.set_quick_replies(&validated).await?;
    Ok(Json(saved))
}

#[cfg(test)]
mod tests {
    use super::csv_escape;

    #[test]
    fn test_csv_escape_rfc4180() {
        assert_eq!(csv_escape("10-A"), "10-A");
        assert_eq!(csv_escape("Ali, Veli"), "\"Ali, Veli\"");
        assert_eq!(csv_escape("Evet \"tamam\""), "\"Evet \"\"tamam\"\"\"");
        assert_eq!(csv_escape("Satır1\nSatır2"), "\"Satır1\nSatır2\"");
        assert_eq!(csv_escape("Satır1\r\nSatır2"), "\"Satır1\r\nSatır2\"");
        // CSV formül enjeksiyonu koruması
        assert_eq!(csv_escape("=CMD()"), "'=CMD()");
        assert_eq!(csv_escape("+1+1"), "'+1+1");
        assert_eq!(csv_escape("-2+3"), "'-2+3");
        assert_eq!(csv_escape("@SUM(A1:A2)"), "'@SUM(A1:A2)");
        assert_eq!(csv_escape("\tsecret"), "'\tsecret");
        assert_eq!(csv_escape("\rformula"), "\"'\rformula\"");
        assert_eq!(csv_escape("=HYPERLINK(\"a\",\"b\")"), "\"'=HYPERLINK(\"\"a\"\",\"\"b\"\")\"");
    }
}
