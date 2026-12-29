//! Merkezi sunucu WebSocket istemcisi, üstel geri çekilme ve heartbeat yönetimi.

use crate::config::AgentConfig;
use crate::popup_runner::{AnnouncementQueue, PopupRunner, ProcessPopupRunner};
use crate::session::detect_session;
use futures_util::{SinkExt, StreamExt};
use protocol::{AgentToServer, PopupInput, ServerToAgent};
use rand::Rng;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

const HEARTBEAT_INTERVAL_SECS: u64 = 15;
const MIN_BACKOFF_MS: u64 = 1_000;
const MAX_BACKOFF_MS: u64 = 30_000;

/// 1s..30s aralığında üstel geri çekilme + rastgele jitter süresi hesaplar.
pub fn backoff_delay(attempt: u32) -> Duration {
    let shift = attempt.min(5);
    let base_ms = (MIN_BACKOFF_MS.saturating_mul(1u64 << shift)).min(MAX_BACKOFF_MS);
    let max_jitter_ms = (base_ms / 4).min(MAX_BACKOFF_MS - base_ms);
    let jitter_ms = if max_jitter_ms > 0 {
        rand::thread_rng().gen_range(0..=max_jitter_ms)
    } else {
        0
    };
    Duration::from_millis((base_ms + jitter_ms).clamp(MIN_BACKOFF_MS, MAX_BACKOFF_MS))
}

/// Tahta ajanını varsayılan `ProcessPopupRunner` ile kalıcı yeniden bağlanma döngüsünde çalıştırır.
pub async fn run_agent(config: AgentConfig) {
    let runner = Arc::new(ProcessPopupRunner::new(config.popup_bin.clone()));
    run_agent_with_runner(config, runner).await;
}

/// Tahta ajanını özel bir `PopupRunner` ile çalıştırır (entegrasyon testleri için de uygundur).
pub async fn run_agent_with_runner<R: PopupRunner + 'static>(config: AgentConfig, runner: Arc<R>) {
    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<AgentToServer>();
    let detector_cfg = config.clone();
    let queue = AnnouncementQueue::new(runner, move || detect_session(&detector_cfg), outgoing_tx);
    let mut pending_outgoing: Option<AgentToServer> = None;
    let mut attempt: u32 = 0;

    loop {
        match connect_and_run(&config, &queue, &mut outgoing_rx, &mut pending_outgoing).await {
            Ok(()) => {
                info!("Sunucu bağlantısı kapandı, yeniden bağlanılacak.");
                attempt = 0;
            }
            Err(err) => {
                warn!(attempt, "Sunucuya bağlanılamadı: {err}");
            }
        }

        let delay = backoff_delay(attempt);
        info!(delay_ms = delay.as_millis() as u64, "Yeniden bağlantı bekleniyor");
        tokio::time::sleep(delay).await;
        attempt = attempt.saturating_add(1);
    }
}

async fn connect_and_run(
    config: &AgentConfig,
    queue: &AnnouncementQueue,
    outgoing_rx: &mut mpsc::UnboundedReceiver<AgentToServer>,
    pending_outgoing: &mut Option<AgentToServer>,
) -> Result<(), String> {
    let mut request = config
        .server_url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("Geçersiz WebSocket adresi: {e}"))?;

    let auth_value = HeaderValue::from_str(&format!("Bearer {}", config.token))
        .map_err(|e| format!("Geçersiz Authorization başlığı: {e}"))?;
    request.headers_mut().insert("Authorization", auth_value);

    let (ws_stream, _response) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|e| format!("WebSocket bağlantı hatası: {e}"))?;

    info!(
        server_url = %config.server_url,
        board_id = %config.board_id,
        board_name = %config.board_name,
        "Merkezi sunucuya bağlanıldı"
    );

    let (mut ws_tx, mut ws_rx) = ws_stream.split();

    // İlk kayıt mesajını gönder
    let initial_session = detect_session(config);
    let register_msg = AgentToServer::Register {
        board_id: config.board_id.clone(),
        board_name: config.board_name.clone(),
        hostname: config.hostname.clone(),
        active_user: initial_session.active_user,
        is_locked: initial_session.is_locked,
        agent_version: env!("CARGO_PKG_VERSION").to_string(),
    };
    send_agent_message(&mut ws_tx, &register_msg).await?;

    // Önceki bağlantıda gönderilemeden kopan bir sonuç varsa ilk olarak onu ilet
    if let Some(msg) = pending_outgoing.take() {
        if let Err(err) = send_agent_message(&mut ws_tx, &msg).await {
            *pending_outgoing = Some(msg);
            return Err(err);
        }
    }

    let mut heartbeat = tokio::time::interval(Duration::from_secs(HEARTBEAT_INTERVAL_SECS));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // İlk anlık tick'i tüket
    heartbeat.tick().await;

    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                let session = detect_session(config);
                let hb = AgentToServer::Heartbeat {
                    active_user: session.active_user,
                    is_locked: session.is_locked,
                };
                if let Err(err) = send_agent_message(&mut ws_tx, &hb).await {
                    warn!("Heartbeat gönderilemedi: {err}");
                    break;
                }
            }
            Some(msg) = outgoing_rx.recv() => {
                if let Err(err) = send_agent_message(&mut ws_tx, &msg).await {
                    warn!("Sunucuya mesaj gönderilemedi: {err}");
                    *pending_outgoing = Some(msg);
                    break;
                }
            }
            incoming = ws_rx.next() => {
                let Some(frame) = incoming else {
                    break;
                };
                match frame {
                    Ok(Message::Text(text)) => {
                        match serde_json::from_str::<ServerToAgent>(&text) {
                            Ok(ServerToAgent::Registered { server_time }) => {
                                info!(%server_time, "Sunucu kaydı onaylandı");
                            }
                            Ok(ServerToAgent::ShowAnnouncement {
                                announcement_id,
                                body,
                                reply_type,
                                important,
                                quick_replies,
                                timeout_secs,
                            }) => {
                                info!(%announcement_id, "Duyuru alındı, kuyruğa ekleniyor");
                                queue.enqueue(PopupInput {
                                    announcement_id,
                                    body,
                                    reply_type,
                                    important,
                                    quick_replies,
                                    timeout_secs,
                                });
                            }
                            Ok(ServerToAgent::Ping) => {
                                debug!("Sunucudan uygulama Ping mesajı alındı");
                                if ws_tx.send(Message::Pong(Vec::new().into())).await.is_err() {
                                    break;
                                }
                            }
                            Err(err) => {
                                warn!("Geçersiz sunucu JSON mesajı: {err}");
                            }
                        }
                    }
                    Ok(Message::Ping(payload)) => {
                        if ws_tx.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Ok(Message::Close(_)) => {
                        debug!("Sunucu bağlantıyı kapattı");
                        break;
                    }
                    Ok(_) => {}
                    Err(err) => {
                        warn!("WebSocket okuma hatası: {err}");
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}

async fn send_agent_message<S>(ws_tx: &mut S, msg: &AgentToServer) -> Result<(), String>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    let text = serde_json::to_string(msg)
        .map_err(|e| format!("AgentToServer serileştirme hatası: {e}"))?;
    ws_tx
        .send(Message::Text(text.into()))
        .await
        .map_err(|e| format!("WebSocket yazma hatası: {e}"))
}
