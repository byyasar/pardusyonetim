//! Tahta ajanı (`/ws/agent`) ve Web UI (`/ws/ui`) WebSocket işleyicileri.

use crate::auth::{constant_time_eq, extract_bearer_token, extract_session_token};
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{ConnectInfo, FromRequestParts, State, WebSocketUpgrade};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use protocol::{AgentToServer, ServerToAgent, UiEvent};
use serde_json::json;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tracing::{debug, info, warn};
use uuid::Uuid;

/// Ajanlar her 15 sn'de bir heartbeat gönderir; 45 sn sessizlik ölü TCP bağlantısı sayılır.
const AGENT_WS_READ_TIMEOUT: Duration = Duration::from_secs(45);

/// İstek uzantılarından istemci IP adresini güvenli şekilde okuyan çıkarıcı.
/// Test ortamında `ConnectInfo` yoksa `"unknown"` döner.
pub struct OptionalPeerIp(pub String);

impl<S> FromRequestParts<S> for OptionalPeerIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip().to_string())
            .unwrap_or_else(|| "unknown".to_string());
        Ok(OptionalPeerIp(ip))
    }
}

/// Tahta ajanları için Bearer token doğrulamalı WebSocket yükseltme işleyicisi.
pub async fn ws_agent_handler(
    headers: HeaderMap,
    OptionalPeerIp(peer_ip): OptionalPeerIp,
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

    ws.on_upgrade(move |socket| handle_agent_socket(socket, state, peer_ip))
}

async fn handle_agent_socket(socket: WebSocket, state: Arc<AppState>, peer_ip: String) {
    let conn_id = Uuid::new_v4();
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerToAgent>();
    let (audio_tx, mut audio_rx) =
        mpsc::channel::<axum::body::Bytes>(crate::state::AGENT_AUDIO_CHANNEL_CAPACITY);
    let mut pending_tx = Some((tx, audio_tx));
    let mut registered_board_id: Option<String> = None;

    let (mut ws_tx, mut ws_rx) = socket.split();

    let mut send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                maybe_msg = rx.recv() => {
                    let Some(msg) = maybe_msg else {
                        break;
                    };
                    match serde_json::to_string(&msg) {
                        Ok(text) => {
                            if ws_tx.send(Message::Text(text.into())).await.is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            warn!("ServerToAgent serileştirme hatası: {err}");
                        }
                    }
                }
                maybe_chunk = audio_rx.recv() => {
                    if let Some(chunk) = maybe_chunk {
                        if ws_tx.send(Message::Binary(chunk)).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
        let _ = ws_tx.send(Message::Close(None)).await;
    });

    loop {
        tokio::select! {
            _ = &mut send_task => {
                debug!(%conn_id, "Ajan yazma görevi sonlandı, bağlantı kapatılıyor.");
                break;
            }
            incoming = tokio::time::timeout(AGENT_WS_READ_TIMEOUT, ws_rx.next()) => {
                let frame = match incoming {
                    Ok(Some(frame)) => frame,
                    Ok(None) => break,
                    Err(_) => {
                        warn!(
                            %conn_id,
                            board_id = ?registered_board_id,
                            "Ajan WebSocket okuma zaman aşımı (45 sn), bağlantı kapatılıyor."
                        );
                        break;
                    }
                };
                match frame {
                    Ok(Message::Text(text)) => {
                        match serde_json::from_str::<AgentToServer>(&text) {
                            Ok(AgentToServer::Register {
                                board_id,
                                board_name,
                                hostname,
                                active_user,
                                is_locked,
                                agent_version,
                                mac_address,
                                broadcast_ip,
                                subnet_cidr,
                            }) => {
                                if let Some(ref existing_board_id) = registered_board_id {
                                    warn!(
                                        %existing_board_id,
                                        attempted_board_id = %board_id,
                                        %conn_id,
                                        "Aynı WebSocket bağlantısı üzerinden mükerrer Register mesajı reddedildi"
                                    );
                                    continue;
                                }
                                let normalized_mac = mac_address
                                    .as_deref()
                                    .and_then(|m| protocol::normalize_mac_address(m).ok());
                                let clean_broadcast = broadcast_ip
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| s.parse::<std::net::Ipv4Addr>().is_ok())
                                    .map(str::to_string);
                                let clean_subnet = subnet_cidr
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                info!(
                                    %board_id,
                                    %board_name,
                                    %peer_ip,
                                    %agent_version,
                                    mac = ?normalized_mac,
                                    subnet = ?clean_subnet,
                                    "Tahta ajanı kayıt oldu"
                                );
                                match state
                                    .db
                                    .upsert_board_on_register_with_network(
                                        &board_id,
                                        &board_name,
                                        &hostname,
                                        &peer_ip,
                                        active_user.as_deref(),
                                        is_locked,
                                        &agent_version,
                                        normalized_mac.as_deref(),
                                        clean_broadcast.as_deref(),
                                        clean_subnet.as_deref(),
                                    )
                                    .await
                                {
                                    Ok(board) => {
                                        if let Some((sender, audio_sender)) = pending_tx.take() {
                                            state
                                                .register_agent_with_audio(
                                                    board_id.clone(),
                                                    conn_id,
                                                    sender,
                                                    audio_sender,
                                                )
                                                .await;
                                        }
                                        registered_board_id = Some(board_id.clone());
                                        state.send_to_agent(
                                            &board_id,
                                            ServerToAgent::Registered {
                                                server_time: Utc::now().to_rfc3339(),
                                            },
                                        )
                                        .await;
                                        state.sync_signage_to_board(&board_id).await;
                                        state.broadcast_ui(UiEvent::BoardUpdated(board));
                                    }
                                    Err(err) => {
                                        warn!(%board_id, "Tahta kaydı DB hatası: {err}");
                                    }
                                }
                            }
                            Ok(AgentToServer::Heartbeat {
                                active_user,
                                is_locked,
                            }) => {
                                if let Some(ref board_id) = registered_board_id {
                                    match state
                                        .db
                                        .update_board_heartbeat(
                                            board_id,
                                            active_user.as_deref(),
                                            is_locked,
                                        )
                                        .await
                                    {
                                        Ok(Some(board)) => {
                                            state.broadcast_ui(UiEvent::BoardUpdated(board));
                                        }
                                        Ok(None) => {}
                                        Err(err) => {
                                            warn!(%board_id, "Heartbeat DB hatası: {err}");
                                        }
                                    }
                                }
                            }
                            Ok(AgentToServer::AnnouncementResult {
                                announcement_id,
                                status,
                                reply_text,
                                teacher_name,
                                responded_at,
                            }) => {
                                if let Some(ref board_id) = registered_board_id {
                                    match state
                                        .db
                                        .update_delivery_result(
                                            &announcement_id,
                                            board_id,
                                            status,
                                            reply_text.as_deref(),
                                            teacher_name.as_deref(),
                                            &responded_at,
                                        )
                                        .await
                                    {
                                        Ok(Some(delivery)) => {
                                            state.broadcast_ui(UiEvent::DeliveryUpdated(delivery));
                                        }
                                        Ok(None) => {
                                            debug!(
                                                %announcement_id,
                                                %board_id,
                                                "Eşleşen teslimat kaydı bulunamadı"
                                            );
                                        }
                                        Err(err) => {
                                            warn!(
                                                %announcement_id,
                                                %board_id,
                                                "Teslimat sonucu DB hatası: {err}"
                                            );
                                        }
                                    }
                                }
                            }
                            Ok(AgentToServer::FileTransferResult {
                                transfer_id,
                                ok,
                                saved_path,
                                error,
                            }) => {
                                if let Some(ref board_id) = registered_board_id {
                                    let board_name = state
                                        .db
                                        .get_board(board_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|b| b.name)
                                        .unwrap_or_else(|| board_id.clone());
                                    let file_name = state
                                        .get_file_transfer_info(&transfer_id)
                                        .await
                                        .map(|(n, _)| n)
                                        .unwrap_or_default();
                                    state.broadcast_ui(UiEvent::FileTransferUpdated(
                                        protocol::FileTransferStatus {
                                            transfer_id,
                                            board_id: board_id.clone(),
                                            board_name,
                                            file_name,
                                            ok,
                                            saved_path,
                                            error,
                                            updated_at: Utc::now().to_rfc3339(),
                                        },
                                    ));
                                }
                            }
                            Ok(AgentToServer::SignageStatus {
                                lockscreen_active_id,
                                lockscreen_error,
                                break_board_active,
                                break_board_error,
                                last_sync_at,
                            }) => {
                                if let Some(ref board_id) = registered_board_id {
                                    let board_name = state
                                        .db
                                        .get_board(board_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|b| b.name)
                                        .unwrap_or_else(|| board_id.clone());
                                    let status = protocol::SignageBoardStatus {
                                        board_id: board_id.clone(),
                                        board_name,
                                        lockscreen_active_id,
                                        lockscreen_error,
                                        break_board_active,
                                        break_board_error,
                                        last_sync_at,
                                    };
                                    state.update_signage_status(status.clone()).await;
                                    state.broadcast_ui(UiEvent::SignageBoardStatusUpdated(status));
                                }
                            }
                            Ok(AgentToServer::DeviceControlResult {
                                command_id,
                                action,
                                ok,
                                error,
                            }) => {
                                if let Some(ref board_id) = registered_board_id {
                                    let board_name = state
                                        .db
                                        .get_board(board_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|b| b.name)
                                        .unwrap_or_else(|| board_id.clone());
                                    state.broadcast_ui(UiEvent::DeviceControlUpdated(
                                        protocol::DeviceControlStatus {
                                            command_id,
                                            board_id: board_id.clone(),
                                            board_name,
                                            action,
                                            ok,
                                            error,
                                            updated_at: Utc::now().to_rfc3339(),
                                        },
                                    ));
                                }
                            }
                            Ok(AgentToServer::WolRelayResult {
                                request_id,
                                target_board_id,
                                ok,
                                error,
                            }) => {
                                if let Some(ref relay_board_id) = registered_board_id {
                                    let relay_name = state
                                        .db
                                        .get_board(relay_board_id)
                                        .await
                                        .ok()
                                        .flatten()
                                        .map(|b| b.name)
                                        .unwrap_or_else(|| relay_board_id.clone());
                                    let target_board =
                                        state.db.get_board(&target_board_id).await.ok().flatten();
                                    let target_name = target_board
                                        .as_ref()
                                        .map(|b| b.name.clone())
                                        .unwrap_or_else(|| target_board_id.clone());
                                    let mac_address =
                                        target_board.and_then(|b| b.mac_address);
                                    state.broadcast_ui(UiEvent::WolResultUpdated(
                                        protocol::WolDispatchResult {
                                            request_id,
                                            board_id: target_board_id,
                                            board_name: target_name,
                                            mac_address,
                                            sent_from_server: true,
                                            relay_board_id: Some(relay_board_id.clone()),
                                            relay_board_name: Some(relay_name),
                                            relay_ok: Some(ok),
                                            error,
                                            updated_at: Utc::now().to_rfc3339(),
                                        },
                                    ));
                                }
                            }
                            Ok(AgentToServer::VncError { session_id, error }) => {
                                warn!(%session_id, %error, "Ajan VNC hatası bildirdi");
                                state.fail_vnc_session(&session_id, error).await;
                            }
                            Err(err) => {
                                warn!("Geçersiz ajan JSON mesajı: {err}");
                            }
                        }
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(err) => {
                        debug!("Ajan WebSocket okuma hatası: {err}");
                        break;
                    }
                }
            }
        }
    }

    send_task.abort();

    if let Some(board_id) = registered_board_id {
        if state.unregister_agent_if_matches(&board_id, conn_id).await {
            info!(%board_id, "Tahta ajanı bağlantısı kesildi");
            if let Ok(Some(board)) = state.db.set_board_offline(&board_id).await {
                state.broadcast_ui(UiEvent::BoardUpdated(board));
            }
        }
    }
}

/// Yönetici Web UI canlı olay akışı için oturum çerezi doğrulamalı WebSocket işleyicisi.
pub async fn ws_ui_handler(
    headers: HeaderMap,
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

    ws.on_upgrade(move |socket| handle_ui_socket(socket, state))
}

async fn handle_ui_socket(socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.ui_tx.subscribe();
    let (mut ws_tx, mut ws_rx) = socket.split();

    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(ui_event) => {
                        match serde_json::to_string(&ui_event) {
                            Ok(text) => {
                                if ws_tx.send(Message::Text(text.into())).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                warn!("UiEvent serileştirme hatası: {err}");
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        warn!(skipped, "UI WebSocket istemcisi olay kaçırdı");
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
}
