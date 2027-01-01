//! VNC ters WebSocket tüneli oturum yönetimi ve ikili (binary) RFB köprüsü.

use crate::api::ApiError;
use crate::auth::{constant_time_eq, extract_bearer_token, extract_session_token, AuthenticatedAdmin};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use protocol::ServerToAgent;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};
use uuid::Uuid;

const VNC_CHANNEL_CAPACITY: usize = 128;
const VNC_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

/// Sunucuda bellek içinde tutulan tek kullanımlık VNC köprü oturumu.
pub struct VncBridgeSession {
    pub board_id: String,
    pub ui_claimed: bool,
    pub agent_claimed: bool,
    pub failed_error: Option<String>,
    ui_to_agent_tx: mpsc::Sender<Bytes>,
    ui_to_agent_rx: Option<mpsc::Receiver<Bytes>>,
    agent_to_ui_tx: mpsc::Sender<Bytes>,
    agent_to_ui_rx: Option<mpsc::Receiver<Bytes>>,
    close_tx: watch::Sender<Option<String>>,
}

pub struct VncEndpointChannels {
    pub board_id: String,
    pub tx: mpsc::Sender<Bytes>,
    pub rx: mpsc::Receiver<Bytes>,
    pub close_tx: watch::Sender<Option<String>>,
    pub close_rx: watch::Receiver<Option<String>>,
}

impl VncBridgeSession {
    pub fn new(board_id: String) -> Self {
        let (ui_to_agent_tx, ui_to_agent_rx) = mpsc::channel(VNC_CHANNEL_CAPACITY);
        let (agent_to_ui_tx, agent_to_ui_rx) = mpsc::channel(VNC_CHANNEL_CAPACITY);
        let (close_tx, _) = watch::channel(None);
        Self {
            board_id,
            ui_claimed: false,
            agent_claimed: false,
            failed_error: None,
            ui_to_agent_tx,
            ui_to_agent_rx: Some(ui_to_agent_rx),
            agent_to_ui_tx,
            agent_to_ui_rx: Some(agent_to_ui_rx),
            close_tx,
        }
    }

    pub fn claim_ui(&mut self) -> Option<VncEndpointChannels> {
        if self.ui_claimed {
            return None;
        }
        let rx = self.agent_to_ui_rx.take()?;
        self.ui_claimed = true;
        Some(VncEndpointChannels {
            board_id: self.board_id.clone(),
            tx: self.ui_to_agent_tx.clone(),
            rx,
            close_tx: self.close_tx.clone(),
            close_rx: self.close_tx.subscribe(),
        })
    }

    pub fn claim_agent(&mut self) -> Option<VncEndpointChannels> {
        if self.agent_claimed {
            return None;
        }
        let rx = self.ui_to_agent_rx.take()?;
        self.agent_claimed = true;
        Some(VncEndpointChannels {
            board_id: self.board_id.clone(),
            tx: self.agent_to_ui_tx.clone(),
            rx,
            close_tx: self.close_tx.clone(),
            close_rx: self.close_tx.subscribe(),
        })
    }

    pub fn signal_close(&self, reason: String) {
        let _ = self.close_tx.send(Some(reason));
    }

    pub fn both_claimed(&self) -> bool {
        self.ui_claimed && self.agent_claimed
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct CreateVncSessionRequest {
    #[serde(default)]
    pub view_only: bool,
}

#[derive(Debug, Serialize)]
pub struct CreateVncSessionResponse {
    pub session_id: String,
    pub board_id: String,
    pub board_name: String,
    pub view_only: bool,
    pub url: String,
}

/// `POST /api/boards/{id}/vnc/session` — Tek kullanımlık VNC ters tünel oturumu başlatır.
pub async fn create_vnc_session(
    AuthenticatedAdmin(username): AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
    Path(board_id): Path<String>,
    body: Option<Json<CreateVncSessionRequest>>,
) -> Result<Json<CreateVncSessionResponse>, ApiError> {
    let view_only = body.map(|Json(req)| req.view_only).unwrap_or(false);

    let board = state
        .db
        .get_board(&board_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("Tahta bulunamadı.".to_string()))?;

    if !state.is_board_online(&board_id).await {
        return Err(ApiError::BadRequest(
            "Tahta şu an çevrimdışı; VNC bağlantısı başlatılamaz.".to_string(),
        ));
    }

    if !board.agent_version.is_empty() && protocol::semver_is_newer(&board.agent_version, "0.5.5") {
        return Err(ApiError::BadRequest(format!(
            "Bu tahtadaki ajan sürümü (v{}) VNC desteklemiyor. Lütfen v0.5.5 sürümüne güncellenmesini bekleyin.",
            board.agent_version
        )));
    }

    let session_id = Uuid::new_v4().to_string();
    state
        .register_vnc_session(session_id.clone(), board_id.clone())
        .await;

    let sent = state
        .send_to_agent(
            &board_id,
            ServerToAgent::StartVnc {
                session_id: session_id.clone(),
                view_only,
            },
        )
        .await;

    if !sent {
        state.remove_vnc_session(&session_id).await;
        return Err(ApiError::BadRequest(
            "Tahta ajanına VNC başlatma komutu iletilemedi.".to_string(),
        ));
    }

    // 30 sn içinde her iki taraf da bağlanmazsa oturumu temizle
    let state_cleanup = Arc::clone(&state);
    let sid_cleanup = session_id.clone();
    let bid_cleanup = board_id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(VNC_HANDSHAKE_TIMEOUT).await;
        if state_cleanup
            .expire_unpaired_vnc_session(&sid_cleanup)
            .await
        {
            warn!(session_id = %sid_cleanup, board_id = %bid_cleanup, "VNC oturumu eşleşme zaman aşımına uğradı");
            let _ = state_cleanup
                .send_to_agent(
                    &bid_cleanup,
                    ServerToAgent::StopVnc {
                        session_id: sid_cleanup,
                    },
                )
                .await;
        }
    });

    info!(
        %username,
        %board_id,
        %session_id,
        view_only,
        "VNC oturumu oluşturuldu"
    );

    let encoded_name = url_encode_component(&board.name);
    let view_flag = if view_only { "1" } else { "0" };
    let url = format!("/vnc.html?session={session_id}&board={encoded_name}&view_only={view_flag}");

    Ok(Json(CreateVncSessionResponse {
        session_id,
        board_id,
        board_name: board.name,
        view_only,
        url,
    }))
}

/// `GET /ws/vnc-ui/{session_id}` — Yönetici tarayıcısı (noVNC) WebSocket uç noktası.
pub async fn ws_vnc_ui_handler(
    headers: HeaderMap,
    Path(session_id): Path<String>,
    State(state): State<Arc<AppState>>,
    ws: WebSocketUpgrade,
) -> Response {
    let valid_session = match extract_session_token(&headers) {
        Some(token) => state.sessions.validate_session(&token).await.is_some(),
        None => false,
    };

    if !valid_session {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Oturum açmanız gerekiyor." })),
        )
            .into_response();
    }

    if let Some(err_msg) = state.get_vnc_failed_error(&session_id).await {
        state.remove_vnc_session(&session_id).await;
        return ws.protocols(["binary"]).on_upgrade(move |mut socket| async move {
            let truncated: String = err_msg.chars().take(120).collect();
            let _ = socket
                .send(Message::Close(Some(CloseFrame {
                    code: 4000,
                    reason: truncated.into(),
                })))
                .await;
        });
    }

    let Some(channels) = state.claim_vnc_ui(&session_id).await else {
        return (
            StatusCode::GONE,
            Json(json!({ "error": "VNC oturumu bulunamadı veya zaten kullanıldı." })),
        )
            .into_response();
    };

    ws.protocols(["binary"]).on_upgrade(move |socket| {
        run_vnc_ws_side(socket, state, session_id, channels, true)
    })
}

/// `GET /ws/vnc-agent/{session_id}` — Tahta ajanı ters VNC tüneli WebSocket uç noktası.
pub async fn ws_vnc_agent_handler(
    headers: HeaderMap,
    Path(session_id): Path<String>,
    State(state): State<Arc<AppState>>,
    ws: WebSocketUpgrade,
) -> Response {
    let authorized = extract_bearer_token(&headers)
        .map(|token| constant_time_eq(token.as_bytes(), state.config.agent_token.as_bytes()))
        .unwrap_or(false);

    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Geçersiz veya eksik ajan yetkilendirme anahtarı." })),
        )
            .into_response();
    }

    let Some(channels) = state.claim_vnc_agent(&session_id).await else {
        return (
            StatusCode::GONE,
            Json(json!({ "error": "VNC oturumu bulunamadı veya zaten kullanıldı." })),
        )
            .into_response();
    };

    ws.on_upgrade(move |socket| run_vnc_ws_side(socket, state, session_id, channels, false))
}

async fn run_vnc_ws_side(
    socket: WebSocket,
    state: Arc<AppState>,
    session_id: String,
    channels: VncEndpointChannels,
    is_ui: bool,
) {
    let VncEndpointChannels {
        board_id,
        tx,
        mut rx,
        close_tx,
        mut close_rx,
    } = channels;

    let (mut ws_tx, mut ws_rx) = socket.split();
    let role = if is_ui { "UI" } else { "Ajan" };
    debug!(%session_id, %board_id, role, "VNC WebSocket bağlantısı kuruldu");

    let mut close_reason: Option<String> = None;

    loop {
        tokio::select! {
            changed = close_rx.changed() => {
                if changed.is_ok() {
                    close_reason = close_rx.borrow().clone();
                }
                break;
            }
            maybe_out = rx.recv() => {
                let Some(payload) = maybe_out else {
                    break;
                };
                if ws_tx.send(Message::Binary(payload)).await.is_err() {
                    break;
                }
            }
            incoming = ws_rx.next() => {
                let Some(frame) = incoming else {
                    break;
                };
                match frame {
                    Ok(Message::Binary(data)) => {
                        if tx.send(data).await.is_err() {
                            break;
                        }
                    }
                    Ok(Message::Ping(p)) => {
                        let _ = ws_tx.send(Message::Pong(p)).await;
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(err) => {
                        debug!(%session_id, role, "VNC WebSocket okuma hatası: {err}");
                        break;
                    }
                }
            }
        }
    }

    let frame = close_reason.map(|reason| {
        let truncated: String = reason.chars().take(120).collect();
        CloseFrame {
            code: 1000,
            reason: truncated.into(),
        }
    });
    let _ = ws_tx.send(Message::Close(frame)).await;
    let _ = close_tx.send(Some("VNC oturumu sonlandırıldı.".to_string()));

    state.remove_vnc_session(&session_id).await;
    if is_ui {
        let _ = state
            .send_to_agent(
                &board_id,
                ServerToAgent::StopVnc {
                    session_id: session_id.clone(),
                },
            )
            .await;
    }

    debug!(%session_id, %board_id, role, "VNC WebSocket bağlantısı kapandı");
}

fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
