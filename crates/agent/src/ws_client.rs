//! Merkezi sunucu WebSocket istemcisi, üstel geri çekilme ve heartbeat yönetimi.

use crate::config::AgentConfig;
use crate::popup_runner::{AnnouncementQueue, PopupRunner, ProcessPopupRunner};
use crate::session::detect_session;
use crate::tray::{spawn_tray, TrayCommand, TrayHandle};
use crate::updater;
use crate::voice_player::VoicePlayer;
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
    let (tray_cmd_tx, mut tray_cmd_rx) = mpsc::unbounded_channel::<TrayCommand>();
    let tray = spawn_tray(
        config.board_name.clone(),
        env!("CARGO_PKG_VERSION").to_string(),
        tray_cmd_tx,
    );
    // İlk durum dosyasını (/run/etap-mys/status.json) hemen oluştur
    tray.update(|_| {});

    // Arka plan güncelleme ve sistem tepsisi komut işçisi
    let upd_cfg = config.clone();
    let upd_tray = tray.clone();
    tokio::spawn(async move {
        let current_version = env!("CARGO_PKG_VERSION");
        let mut periodic = tokio::time::interval(Duration::from_secs(600));
        periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ipc_poll = tokio::time::interval(Duration::from_secs(1));
        ipc_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // İlk kontrolü 5 sn sonra yap (bağlantı oturduktan sonra)
        tokio::time::sleep(Duration::from_secs(5)).await;
        run_update_check(&upd_cfg, current_version, &upd_tray, false).await;
        periodic.tick().await;

        loop {
            tokio::select! {
                _ = periodic.tick() => {
                    run_update_check(&upd_cfg, current_version, &upd_tray, false).await;
                }
                _ = ipc_poll.tick() => {
                    if let Some(cmd) = crate::tray_ipc::poll_ipc_command() {
                        match cmd {
                            TrayCommand::CheckUpdate => {
                                run_update_check(&upd_cfg, current_version, &upd_tray, true).await;
                            }
                            TrayCommand::ApplyUpdate => {
                                run_apply_update(&upd_cfg, &upd_tray).await;
                            }
                            TrayCommand::QuitWithPassword(pw) => {
                                handle_verified_quit(&upd_cfg, &upd_tray, pw, false).await;
                            }
                            TrayCommand::Quit => {}
                        }
                    }
                }
                cmd = tray_cmd_rx.recv() => {
                    match cmd {
                        Some(TrayCommand::CheckUpdate) => {
                            run_update_check(&upd_cfg, current_version, &upd_tray, true).await;
                        }
                        Some(TrayCommand::ApplyUpdate) => {
                            run_apply_update(&upd_cfg, &upd_tray).await;
                        }
                        Some(TrayCommand::Quit) => {
                            if let Ok(Some(pw)) = tokio::task::spawn_blocking(
                                crate::exit_auth::prompt_admin_password,
                            )
                            .await
                            {
                                handle_verified_quit(&upd_cfg, &upd_tray, pw, true).await;
                            }
                        }
                        Some(TrayCommand::QuitWithPassword(pw)) => {
                            handle_verified_quit(&upd_cfg, &upd_tray, pw, false).await;
                        }
                        None => break,
                    }
                }
            }
        }
    });

    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<AgentToServer>();
    let detector_cfg = config.clone();
    let queue = AnnouncementQueue::new(
        runner,
        move || detect_session(&detector_cfg),
        outgoing_tx.clone(),
    );
    let voice_player = VoicePlayer::new();
    let mut pending_outgoing: Option<AgentToServer> = None;
    let mut attempt: u32 = 0;

    loop {
        match connect_and_run(
            &config,
            &queue,
            &voice_player,
            &tray,
            &outgoing_tx,
            &mut outgoing_rx,
            &mut pending_outgoing,
        )
        .await
        {
            Ok(()) => {
                info!("Sunucu bağlantısı kapandı, yeniden bağlanılacak.");
                attempt = 0;
            }
            Err(err) => {
                warn!(attempt, "Sunucuya bağlanılamadı: {err}");
            }
        }

        voice_player.stop_all();
        tray.update(|s| s.connected = false);

        let delay = backoff_delay(attempt);
        info!(delay_ms = delay.as_millis() as u64, "Yeniden bağlantı bekleniyor");
        tokio::time::sleep(delay).await;
        attempt = attempt.saturating_add(1);
    }
}

async fn run_update_check(
    config: &AgentConfig,
    current_version: &str,
    tray: &TrayHandle,
    user_initiated: bool,
) {
    match updater::check_for_update(&config.server_url, &config.token, current_version).await {
        Ok(Some(info)) => {
            info!(
                latest = %info.latest_version,
                "Sunucuda yeni istemci sürümü bulundu"
            );
            tray.update(|s| {
                s.available_update = Some(info);
                s.last_note = None;
            });
        }
        Ok(None) => {
            if user_initiated {
                info!("İstemci zaten güncel (v{current_version})");
            }
            tray.update(|s| {
                s.available_update = None;
                if user_initiated {
                    s.last_note = Some("Güncel".to_string());
                }
            });
        }
        Err(err) => {
            debug!("Güncelleme kontrolü başarısız: {err}");
            if user_initiated {
                tray.update(|s| {
                    s.last_note = Some("Kontrol başarısız".to_string());
                });
            }
        }
    }
}

async fn handle_verified_quit(
    config: &AgentConfig,
    tray: &TrayHandle,
    password: String,
    show_dialog: bool,
) {
    tray.update(|s| {
        s.last_note = Some("Doğrulanıyor...".to_string());
    });
    match updater::verify_admin_password(&config.server_url, &config.token, &password).await {
        Ok(true) => {
            info!("Yönetici parolası doğrulandı, ajan kapatılıyor.");
            tray.update(|s| {
                s.connected = false;
                s.last_note = Some("Yönetici kapattı".to_string());
            });
            #[cfg(target_os = "linux")]
            {
                // systemd servisi Restart=always olduğu için servisi temizce durdur
                let _ = tokio::process::Command::new("systemctl")
                    .args(["stop", "etap-mys-agent.service"])
                    .status()
                    .await;
            }
            std::process::exit(0);
        }
        Ok(false) => {
            warn!("Ajan çıkış denemesi reddedildi: yönetici parolası hatalı.");
            tray.update(|s| {
                s.last_note = Some("Parola hatalı".to_string());
            });
            if show_dialog {
                let _ = tokio::task::spawn_blocking(|| {
                    crate::exit_auth::show_error_dialog("Yönetici parolası hatalı!");
                })
                .await;
            }
        }
        Err(err) => {
            warn!("Ajan çıkış parola doğrulaması başarısız: {err}");
            tray.update(|s| {
                s.last_note = Some("Doğrulama başarısız".to_string());
            });
            if show_dialog {
                let msg = format!("Sunucu doğrulaması yapılamadı: {err}");
                let _ = tokio::task::spawn_blocking(move || {
                    crate::exit_auth::show_error_dialog(&msg);
                })
                .await;
            }
        }
    }
}

async fn run_apply_update(config: &AgentConfig, tray: &TrayHandle) {
    let Some(update_info) = tray.snapshot().available_update else {
        return;
    };

    tray.update(|s| {
        s.updating = true;
        s.last_note = None;
    });

    match updater::download_and_verify_update(&config.server_url, &config.token, &update_info).await
    {
        Ok(path) => match updater::apply_downloaded_update(&path).await {
            Ok(should_exit) => {
                tray.update(|s| {
                    s.updating = false;
                    s.available_update = None;
                    s.last_note = Some("Güncelleme uygulandı".to_string());
                });
                if should_exit {
                    std::process::exit(0);
                }
            }
            Err(err) => {
                warn!("Güncelleme uygulanamadı: {err}");
                tray.update(|s| {
                    s.updating = false;
                    s.last_note = Some("Kurulum hatası".to_string());
                });
            }
        },
        Err(err) => {
            warn!("Güncelleme indirilemedi: {err}");
            tray.update(|s| {
                s.updating = false;
                s.last_note = Some("İndirme hatası".to_string());
            });
        }
    }
}

async fn connect_and_run(
    config: &AgentConfig,
    queue: &AnnouncementQueue,
    voice_player: &VoicePlayer,
    tray: &TrayHandle,
    outgoing_tx: &mpsc::UnboundedSender<AgentToServer>,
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
    tray.update(|s| s.connected = true);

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
                            Ok(ServerToAgent::VoiceStart {
                                session_id,
                                sample_rate,
                                channels,
                                chime,
                            }) => {
                                let session = detect_session(config);
                                voice_player.start(session_id, sample_rate, channels, chime, &session);
                            }
                            Ok(ServerToAgent::VoiceStop { session_id }) => {
                                voice_player.stop(&session_id);
                            }
                            Ok(ServerToAgent::PlayAudioClip {
                                clip_id,
                                download_path,
                                sha256,
                                chime,
                            }) => {
                                let server_url = config.server_url.clone();
                                let token = config.token.clone();
                                let vp = voice_player.clone();
                                let session = detect_session(config);
                                tokio::spawn(async move {
                                    crate::file_receiver::download_and_play_audio_clip(
                                        server_url,
                                        token,
                                        clip_id,
                                        download_path,
                                        sha256,
                                        chime,
                                        vp,
                                        session,
                                    )
                                    .await;
                                });
                            }
                            Ok(ServerToAgent::SaveDesktopFile {
                                transfer_id,
                                file_name,
                                download_path,
                                sha256,
                                overwrite,
                            }) => {
                                let server_url = config.server_url.clone();
                                let token = config.token.clone();
                                let session = detect_session(config);
                                let tx = outgoing_tx.clone();
                                tokio::spawn(async move {
                                    let result =
                                        crate::file_receiver::download_and_save_desktop_file(
                                            server_url,
                                            token,
                                            transfer_id,
                                            file_name,
                                            download_path,
                                            sha256,
                                            overwrite,
                                            session,
                                        )
                                        .await;
                                    let _ = tx.send(result);
                                });
                            }
                            Ok(ServerToAgent::CaptureScreenshot {
                                request_id: _,
                                max_width,
                                quality,
                            }) => {
                                let server_url = config.server_url.clone();
                                let token = config.token.clone();
                                let board_id = config.board_id.clone();
                                let session = detect_session(config);
                                tokio::spawn(async move {
                                    crate::screenshot::capture_and_upload_screenshot(
                                        server_url,
                                        token,
                                        board_id,
                                        max_width,
                                        quality,
                                        session,
                                    )
                                    .await;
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
                    Ok(Message::Binary(pcm_bytes)) => {
                        voice_player.push_pcm(&pcm_bytes);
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
