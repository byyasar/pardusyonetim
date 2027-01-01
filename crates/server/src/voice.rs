//! Canlı mikrofon sesli anons WebSocket (`/ws/voice`) ve REST kontrol uç noktaları.

use crate::auth::{extract_session_token, AuthenticatedAdmin};
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use protocol::{VoiceClientControl, VoiceState};
use serde_json::json;
use std::sync::Arc;
use tracing::{debug, info, warn};

/// Tek bir PCM16 binary ses karesinin izin verilen maksimum boyutu (32 KB ≈ 1 sn @ 16 kHz).
const MAX_AUDIO_CHUNK_BYTES: usize = 32 * 1024;
const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 48_000;

/// `GET /api/voice/status` — Aktif canlı sesli anons durumunu döndürür.
pub async fn voice_status(
    _admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Json<VoiceState> {
    Json(state.voice_state().await)
}

/// `POST /api/voice/stop` — Aktif canlı sesli anonsu anında keser.
pub async fn voice_stop(
    admin: AuthenticatedAdmin,
    State(state): State<Arc<AppState>>,
) -> Json<VoiceState> {
    let stopped = state.stop_voice_session(None).await;
    if stopped {
        info!(admin = %admin.0, "Canlı sesli anons yönetici tarafından durduruldu");
    }
    Json(state.voice_state().await)
}

/// `GET /ws/voice` — Oturum çerezi doğrulamalı canlı sesli anons WebSocket yükseltme işleyicisi.
pub async fn ws_voice_handler(
    headers: HeaderMap,
    State(state): State<Arc<AppState>>,
    ws: WebSocketUpgrade,
) -> Response {
    let username = match extract_session_token(&headers) {
        Some(token) => state.sessions.validate_session(&token).await,
        None => None,
    };

    let Some(username) = username else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Oturum açmanız gerekiyor." })),
        )
            .into_response();
    };

    ws.on_upgrade(move |socket| handle_voice_socket(socket, state, username))
}

async fn handle_voice_socket(socket: WebSocket, state: Arc<AppState>, username: String) {
    let (mut ws_tx, mut ws_rx) = socket.split();

    // İlk olarak Start kontrol mesajını bekle
    let (board_ids, sample_rate, chime, playback_mode) = loop {
        match ws_rx.next().await {
            Some(Ok(Message::Text(text))) => {
                match serde_json::from_str::<VoiceClientControl>(&text) {
                    Ok(VoiceClientControl::Start {
                        board_ids,
                        sample_rate,
                        chime,
                        playback_mode,
                    }) => {
                        if board_ids.is_empty() {
                            let _ = ws_tx
                                .send(Message::Text(
                                    json!({
                                        "type": "Error",
                                        "message": "En az bir hedef tahta seçilmelidir."
                                    })
                                    .to_string()
                                    .into(),
                                ))
                                .await;
                            return;
                        }
                        let rate = sample_rate.clamp(MIN_SAMPLE_RATE, MAX_SAMPLE_RATE);
                        break (board_ids, rate, chime, playback_mode);
                    }
                    Ok(VoiceClientControl::Stop) => return,
                    Err(err) => {
                        warn!("Geçersiz /ws/voice kontrol mesajı: {err}");
                        let _ = ws_tx
                            .send(Message::Text(
                                json!({
                                    "type": "Error",
                                    "message": "Geçersiz sesli anons başlatma mesajı."
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                        return;
                    }
                }
            }
            Some(Ok(Message::Ping(p))) => {
                if ws_tx.send(Message::Pong(p)).await.is_err() {
                    return;
                }
            }
            Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
            Some(Ok(_)) => continue,
        }
    };

    let (session_id, target_boards, mut stop_rx) = state
        .start_voice_session(username.clone(), board_ids, sample_rate, chime, playback_mode)
        .await;

    if target_boards.is_empty() {
        let _ = state.stop_voice_session(Some(&session_id)).await;
        let _ = ws_tx
            .send(Message::Text(
                json!({
                    "type": "Error",
                    "message": "Seçili tahtalardan hiçbiri şu an çevrimiçi değil."
                })
                .to_string()
                .into(),
            ))
            .await;
        return;
    }

    info!(
        %session_id,
        admin = %username,
        targets = target_boards.len(),
        sample_rate,
        chime,
        "Canlı sesli anons başladı"
    );

    if ws_tx
        .send(Message::Text(
            json!({
                "type": "Started",
                "session_id": session_id,
                "board_count": target_boards.len(),
            })
            .to_string()
            .into(),
        ))
        .await
        .is_err()
    {
        let _ = state.stop_voice_session(Some(&session_id)).await;
        return;
    }

    loop {
        tokio::select! {
            changed = stop_rx.changed() => {
                if changed.is_err() || *stop_rx.borrow() {
                    debug!(%session_id, "Canlı sesli anons dışarıdan sonlandırıldı");
                    let _ = ws_tx
                        .send(Message::Text(
                            json!({
                                "type": "Stopped",
                                "session_id": session_id,
                            })
                            .to_string()
                            .into(),
                        ))
                        .await;
                    let _ = ws_tx.send(Message::Close(None)).await;
                    break;
                }
            }
            incoming = ws_rx.next() => {
                match incoming {
                    Some(Ok(Message::Binary(data))) => {
                        if !data.is_empty()
                            && data.len() <= MAX_AUDIO_CHUNK_BYTES
                            && data.len() % 2 == 0
                        {
                            state.send_audio_to_agents(&target_boards, data).await;
                        }
                    }
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(VoiceClientControl::Stop) =
                            serde_json::from_str::<VoiceClientControl>(&text)
                        {
                            break;
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        if ws_tx.send(Message::Pong(p)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    if state.stop_voice_session(Some(&session_id)).await {
        info!(%session_id, admin = %username, "Canlı sesli anons sonlandı");
    }
}
