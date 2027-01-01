//! Merkezi sunucu WebSocket istemcisi, üstel geri çekilme ve heartbeat yönetimi.

use crate::break_board::BreakBoardManager;
use crate::config::AgentConfig;
use crate::device_control::DeviceControlManager;
use crate::lockscreen::LockscreenManager;
use crate::network::{detect_primary_network, send_local_wol};
use crate::popup_runner::{AnnouncementQueue, PopupRunner, ProcessPopupRunner};
use crate::session::detect_session;
use crate::tray::{spawn_tray, TrayCommand, TrayHandle};
use crate::updater;
use crate::vnc_tunnel::VncTunnelManager;
use crate::voice_player::VoicePlayer;
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use protocol::{
    AgentToServer, AudioPlaybackMode, AudioPlayerKind, AudioPlayerSpec, BoardSignageConfig,
    PopupInput, ReplyType, ServerToAgent,
};
use rand::Rng;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

const HEARTBEAT_INTERVAL_SECS: u64 = 15;
const WS_CONNECT_TIMEOUT_SECS: u64 = 6;
const WS_DEAD_PEER_TIMEOUT_SECS: u64 = 35;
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
    crate::startup::ensure_autostart(&config);

    let (tray_cmd_tx, mut tray_cmd_rx) = mpsc::unbounded_channel::<TrayCommand>();
    let tray = spawn_tray(
        config.board_name.clone(),
        env!("CARGO_PKG_VERSION").to_string(),
        tray_cmd_tx,
    );
    let live_server_url = Arc::new(RwLock::new(config.server_url.clone()));
    let reconnect_notify = Arc::new(Notify::new());

    // İlk durum dosyasını (/run/etap-mys/status.json) mevcut sunucu adresiyle hemen oluştur
    tray.update(|s| {
        s.server_url = config.server_url.clone();
    });

    // Arka plan güncelleme ve sistem tepsisi komut işçisi
    let upd_cfg = config.clone();
    let upd_tray = tray.clone();
    let upd_url = Arc::clone(&live_server_url);
    let upd_reconnect = Arc::clone(&reconnect_notify);
    tokio::spawn(async move {
        let current_version = env!("CARGO_PKG_VERSION");
        let mut periodic = tokio::time::interval(Duration::from_secs(120));
        periodic.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ipc_poll = tokio::time::interval(Duration::from_secs(1));
        ipc_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // İlk kontrolü 5 sn sonra yap (bağlantı oturduktan sonra)
        tokio::time::sleep(Duration::from_secs(5)).await;
        let cur_url = upd_url.read().map(|g| g.clone()).unwrap_or_else(|_| upd_cfg.server_url.clone());
        run_update_check(&cur_url, &upd_cfg.token, current_version, &upd_tray, false).await;
        periodic.tick().await;

        loop {
            tokio::select! {
                _ = periodic.tick() => {
                    let cur_url = upd_url.read().map(|g| g.clone()).unwrap_or_else(|_| upd_cfg.server_url.clone());
                    run_update_check(&cur_url, &upd_cfg.token, current_version, &upd_tray, false).await;
                }
                _ = ipc_poll.tick() => {
                    if let Some(cmd) = crate::tray_ipc::poll_ipc_command() {
                        let cur_url = upd_url.read().map(|g| g.clone()).unwrap_or_else(|_| upd_cfg.server_url.clone());
                        match cmd {
                            TrayCommand::CheckUpdate => {
                                run_update_check(&cur_url, &upd_cfg.token, current_version, &upd_tray, true).await;
                            }
                            TrayCommand::ApplyUpdate => {
                                run_apply_update(&cur_url, &upd_cfg.token, &upd_tray).await;
                            }
                            TrayCommand::QuitWithPassword(pw) => {
                                handle_verified_quit(&cur_url, &upd_cfg.token, &upd_tray, pw, false).await;
                            }
                            TrayCommand::ChangeServer { new_server_url, password } => {
                                handle_change_server(
                                    &cur_url,
                                    &upd_cfg.token,
                                    &new_server_url,
                                    &password,
                                    &upd_tray,
                                    &upd_url,
                                    &upd_reconnect,
                                    false,
                                )
                                .await;
                            }
                            TrayCommand::Quit | TrayCommand::OpenServerSettings => {}
                        }
                    }
                }
                cmd = tray_cmd_rx.recv() => {
                    let cur_url = upd_url.read().map(|g| g.clone()).unwrap_or_else(|_| upd_cfg.server_url.clone());
                    match cmd {
                        Some(TrayCommand::CheckUpdate) => {
                            run_update_check(&cur_url, &upd_cfg.token, current_version, &upd_tray, true).await;
                        }
                        Some(TrayCommand::ApplyUpdate) => {
                            run_apply_update(&cur_url, &upd_cfg.token, &upd_tray).await;
                        }
                        Some(TrayCommand::OpenServerSettings) => {
                            let url_for_prompt = cur_url.clone();
                            let prompted = tokio::task::spawn_blocking(move || {
                                let pw = crate::exit_auth::prompt_admin_password()?;
                                let addr = crate::exit_auth::prompt_server_address(&url_for_prompt)?;
                                Some((addr, pw))
                            })
                            .await;
                            if let Ok(Some((new_server_url, password))) = prompted {
                                handle_change_server(
                                    &cur_url,
                                    &upd_cfg.token,
                                    &new_server_url,
                                    &password,
                                    &upd_tray,
                                    &upd_url,
                                    &upd_reconnect,
                                    true,
                                )
                                .await;
                            }
                        }
                        Some(TrayCommand::ChangeServer { new_server_url, password }) => {
                            handle_change_server(
                                &cur_url,
                                &upd_cfg.token,
                                &new_server_url,
                                &password,
                                &upd_tray,
                                &upd_url,
                                &upd_reconnect,
                                false,
                            )
                            .await;
                        }
                        Some(TrayCommand::Quit) => {
                            if let Ok(Some(pw)) = tokio::task::spawn_blocking(
                                crate::exit_auth::prompt_admin_password,
                            )
                            .await
                            {
                                handle_verified_quit(&cur_url, &upd_cfg.token, &upd_tray, pw, true).await;
                            }
                        }
                        Some(TrayCommand::QuitWithPassword(pw)) => {
                            handle_verified_quit(&cur_url, &upd_cfg.token, &upd_tray, pw, false).await;
                        }
                        None => break,
                    }
                }
            }
        }
    });

    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<AgentToServer>();
    let (signage_tx, mut signage_rx) = mpsc::unbounded_channel::<BoardSignageConfig>();

    // Arka plan Duyuru Panosu (Kilit Ekranı) + Teneffüs Panosu yöneticisi
    {
        let sig_cfg = config.clone();
        let sig_url = Arc::clone(&live_server_url);
        let sig_out = outgoing_tx.clone();
        tokio::spawn(async move {
            let mut lockscreen = LockscreenManager::new();
            let mut break_board = BreakBoardManager::start().await;
            let mut latest_config: Option<BoardSignageConfig> = None;
            let mut clock_offset_ms: i64 = 0;

            let mut break_tick = tokio::time::interval(Duration::from_secs(1));
            break_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut lock_tick = tokio::time::interval(Duration::from_secs(30));
            lock_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            let send_status = |ls: &LockscreenManager, bb: &BreakBoardManager| {
                let _ = sig_out.send(AgentToServer::SignageStatus {
                    lockscreen_active_id: ls.active_poster_id(),
                    lockscreen_error: ls.last_error(),
                    break_board_active: bb.is_active(),
                    break_board_error: bb.last_error(),
                    last_sync_at: Utc::now().to_rfc3339(),
                });
            };

            loop {
                tokio::select! {
                    Some(cfg) = signage_rx.recv() => {
                        clock_offset_ms = DateTime::parse_from_rfc3339(&cfg.server_time_utc)
                            .map(|srv| srv.with_timezone(&Utc).timestamp_millis() - Utc::now().timestamp_millis())
                            .unwrap_or(0);
                        let cur_url = sig_url
                            .read()
                            .map(|g| g.clone())
                            .unwrap_or_else(|_| sig_cfg.server_url.clone());
                        break_board.update_config(cfg.clone(), cur_url.clone(), sig_cfg.token.clone());
                        let session = detect_session(&sig_cfg);
                        let now_utc = DateTime::from_timestamp_millis(
                            Utc::now().timestamp_millis() + clock_offset_ms,
                        )
                        .unwrap_or_else(Utc::now);
                        let _ = lockscreen
                            .reconcile(&cfg, &cur_url, &sig_cfg.token, now_utc, &session)
                            .await;
                        let _ = break_board.tick(&session);
                        latest_config = Some(cfg);
                        send_status(&lockscreen, &break_board);
                    }
                    _ = break_tick.tick() => {
                        if latest_config.is_some() {
                            let session = detect_session(&sig_cfg);
                            if break_board.tick(&session) {
                                send_status(&lockscreen, &break_board);
                            }
                        }
                    }
                    _ = lock_tick.tick() => {
                        if let Some(ref cfg) = latest_config {
                            let cur_url = sig_url
                                .read()
                                .map(|g| g.clone())
                                .unwrap_or_else(|_| sig_cfg.server_url.clone());
                            let session = detect_session(&sig_cfg);
                            let now_utc = DateTime::from_timestamp_millis(
                                Utc::now().timestamp_millis() + clock_offset_ms,
                            )
                            .unwrap_or_else(Utc::now);
                            if lockscreen
                                .reconcile(cfg, &cur_url, &sig_cfg.token, now_utc, &session)
                                .await
                            {
                                send_status(&lockscreen, &break_board);
                            }
                        }
                    }
                }
            }
        });
    }

    let detector_cfg = config.clone();
    let queue = AnnouncementQueue::new(
        runner,
        move || detect_session(&detector_cfg),
        outgoing_tx.clone(),
    );
    let voice_player = VoicePlayer::new();
    let device_control = DeviceControlManager::new();
    let vnc_manager = VncTunnelManager::new();
    let mut pending_outgoing: Option<AgentToServer> = None;
    let mut attempt: u32 = 0;

    loop {
        let mut active_cfg = config.clone();
        if let Ok(url) = live_server_url.read() {
            active_cfg.server_url = url.clone();
        }
        match connect_and_run(
            &active_cfg,
            &queue,
            &voice_player,
            &device_control,
            &vnc_manager,
            &tray,
            &outgoing_tx,
            &mut outgoing_rx,
            &mut pending_outgoing,
            &reconnect_notify,
            &signage_tx,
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
        vnc_manager.stop_all();
        tray.update(|s| s.connected = false);

        // Mevcut sunucuya bağlanılamadığında (ilk denemede hemen, ardından her 2 denemede bir)
        // yerel ağda UDP broadcast ile yeni sunucu IP'sini otomatik ara.
        if attempt == 0 || attempt % 2 == 0 {
            tray.update(|s| s.last_note = Some("Sunucu aranıyor...".to_string()));
            if attempt == 0 || attempt % 4 == 0 {
                tray.notify_balloon(
                    "ETAP MYS — Sunucu Aranıyor",
                    "Sunucuya ulaşılamıyor, yerel ağda yeni sunucu aranıyor...",
                );
            }
            if let Some(discovered_url) =
                crate::discovery::discover_server_ws_url(&config.token, Duration::from_millis(2500))
                    .await
            {
                let current_url = live_server_url
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| config.server_url.clone());
                if discovered_url != current_url {
                    info!(
                        old_url = %current_url,
                        new_url = %discovered_url,
                        "Sunucu IP değişikliği otomatik tespit edildi, yeni adrese geçiliyor"
                    );
                    if let Err(err) = crate::config::persist_server_url(&discovered_url) {
                        warn!("Keşfedilen sunucu adresi diske yazılamadı: {err}");
                    }
                    if let Ok(mut guard) = live_server_url.write() {
                        *guard = discovered_url.clone();
                    }
                    tray.update(|s| {
                        s.server_url = discovered_url.clone();
                        s.last_note = Some("Sunucu otomatik bulundu".to_string());
                    });
                    tray.notify_balloon(
                        "ETAP MYS — Sunucu Bulundu",
                        &format!("Yeni sunucu bulundu ve bağlanılıyor: {discovered_url}"),
                    );
                    attempt = 0;
                    continue;
                }
            }
        }

        let delay = backoff_delay(attempt);
        info!(delay_ms = delay.as_millis() as u64, "Yeniden bağlantı bekleniyor");
        tokio::select! {
            _ = tokio::time::sleep(delay) => {
                attempt = attempt.saturating_add(1);
            }
            _ = reconnect_notify.notified() => {
                attempt = 0;
            }
        }
    }
}

async fn run_update_check(
    server_url: &str,
    token: &str,
    current_version: &str,
    tray: &TrayHandle,
    user_initiated: bool,
) {
    match updater::check_for_update(server_url, token, current_version).await {
        Ok(Some(info)) => {
            info!(
                latest = %info.latest_version,
                "Sunucuda yeni istemci sürümü bulundu, otomatik güncelleme başlatılıyor"
            );
            tray.update(|s| {
                s.available_update = Some(info);
                s.last_note = Some("Otomatik güncelleniyor...".to_string());
            });
            run_apply_update(server_url, token, tray).await;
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
    server_url: &str,
    token: &str,
    tray: &TrayHandle,
    password: String,
    show_dialog: bool,
) {
    tray.update(|s| {
        s.last_note = Some("Doğrulanıyor...".to_string());
    });
    match updater::verify_admin_password(server_url, token, &password).await {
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

#[allow(clippy::too_many_arguments)]
async fn handle_change_server(
    current_url: &str,
    token: &str,
    new_raw_url: &str,
    password: &str,
    tray: &TrayHandle,
    live_server_url: &Arc<RwLock<String>>,
    reconnect_notify: &Arc<Notify>,
    show_dialog: bool,
) {
    tray.update(|s| {
        s.last_note = Some("Doğrulanıyor...".to_string());
    });

    let normalized = match crate::config::normalize_server_url(new_raw_url) {
        Ok(u) => u,
        Err(err) => {
            let msg = format!("Ayar hatası: {err}");
            tray.update(|s| s.last_note = Some(msg.clone()));
            if show_dialog {
                let _ = tokio::task::spawn_blocking(move || {
                    crate::exit_auth::show_error_dialog(&msg);
                })
                .await;
            }
            return;
        }
    };

    // Önce yeni sunucuda (farklıysa) veya mevcut sunucuda parolayı doğrula;
    // biri reddeder/ulaşılamazsa diğerini de dene.
    let verified = match updater::verify_admin_password(&normalized, token, password).await {
        Ok(true) => Ok(true),
        new_res if normalized != current_url => {
            match updater::verify_admin_password(current_url, token, password).await {
                Ok(true) => Ok(true),
                _ => new_res,
            }
        }
        other => other,
    };

    match verified {
        Ok(true) => {
            if let Err(err) = crate::config::persist_server_url(&normalized) {
                warn!("Yeni sunucu adresi diske yazılamadı: {err}");
                let msg = format!("Ayar hatası: {err}");
                tray.update(|s| s.last_note = Some(msg.clone()));
                if show_dialog {
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::exit_auth::show_error_dialog(&msg);
                    })
                    .await;
                }
                return;
            }

            if let Ok(mut guard) = live_server_url.write() {
                *guard = normalized.clone();
            }
            info!(new_server_url = %normalized, "Ana PC (sunucu) adresi yönetici tarafından güncellendi");
            tray.update(|s| {
                s.server_url = normalized.clone();
                s.last_note = Some("Sunucu güncellendi".to_string());
            });
            reconnect_notify.notify_waiters();

            if show_dialog {
                let info_msg = format!(
                    "Ana PC adresi güncellendi ve bağlantı yenileniyor:\n{normalized}"
                );
                let _ = tokio::task::spawn_blocking(move || {
                    crate::exit_auth::show_info_dialog(&info_msg);
                })
                .await;
            }
        }
        Ok(false) => {
            warn!("Sunucu ayarı değişikliği reddedildi: yönetici parolası hatalı.");
            tray.update(|s| s.last_note = Some("Parola hatalı".to_string()));
            if show_dialog {
                let _ = tokio::task::spawn_blocking(|| {
                    crate::exit_auth::show_error_dialog("Yönetici parolası hatalı!");
                })
                .await;
            }
        }
        Err(err) => {
            warn!("Sunucu ayarı doğrulaması başarısız: {err}");
            tray.update(|s| s.last_note = Some("Doğrulama başarısız".to_string()));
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

async fn run_apply_update(server_url: &str, token: &str, tray: &TrayHandle) {
    let Some(update_info) = tray.snapshot().available_update else {
        return;
    };

    tray.update(|s| {
        s.updating = true;
        s.last_note = None;
    });

    match updater::download_and_verify_update(server_url, token, &update_info).await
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

#[allow(clippy::too_many_arguments)]
async fn connect_and_run(
    config: &AgentConfig,
    queue: &AnnouncementQueue,
    voice_player: &VoicePlayer,
    device_control: &DeviceControlManager,
    vnc_manager: &VncTunnelManager,
    tray: &TrayHandle,
    outgoing_tx: &mpsc::UnboundedSender<AgentToServer>,
    outgoing_rx: &mut mpsc::UnboundedReceiver<AgentToServer>,
    pending_outgoing: &mut Option<AgentToServer>,
    reconnect_notify: &Notify,
    signage_tx: &mpsc::UnboundedSender<BoardSignageConfig>,
) -> Result<(), String> {
    let live_voice_popup_cancel: Arc<
        std::sync::Mutex<Option<(String, tokio::sync::oneshot::Sender<()>)>>,
    > = Arc::new(std::sync::Mutex::new(None));

    let mut request = config
        .server_url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("Geçersiz WebSocket adresi: {e}"))?;

    let auth_value = HeaderValue::from_str(&format!("Bearer {}", config.token))
        .map_err(|e| format!("Geçersiz Authorization başlığı: {e}"))?;
    request.headers_mut().insert("Authorization", auth_value);

    let (ws_stream, _response) = tokio::time::timeout(
        Duration::from_secs(WS_CONNECT_TIMEOUT_SECS),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .map_err(|_| format!("WebSocket bağlantı zaman aşımı ({WS_CONNECT_TIMEOUT_SECS} sn)"))?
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
    let net_info = detect_primary_network();
    let register_msg = AgentToServer::Register {
        board_id: config.board_id.clone(),
        board_name: config.board_name.clone(),
        hostname: config.hostname.clone(),
        active_user: initial_session.active_user,
        is_locked: initial_session.is_locked,
        agent_version: env!("CARGO_PKG_VERSION").to_string(),
        mac_address: net_info.mac_address,
        broadcast_ip: net_info.broadcast_ip,
        subnet_cidr: net_info.subnet_cidr,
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

    let mut last_server_activity = tokio::time::Instant::now();

    loop {
        tokio::select! {
            _ = reconnect_notify.notified() => {
                info!("Sunucu adresi değişti, bağlantı yeni Ana PC'ye aktarılıyor.");
                break;
            }
            _ = heartbeat.tick() => {
                // Yarı-açık (half-open) TCP tespiti: sunucudan 35 sn'dir Pong/mesaj gelmediyse düşür
                if last_server_activity.elapsed() >= Duration::from_secs(WS_DEAD_PEER_TIMEOUT_SECS) {
                    warn!("Sunucudan {} saniyedir yanıt alınamadı (yarı-açık bağlantı), yeniden bağlanılıyor.", WS_DEAD_PEER_TIMEOUT_SECS);
                    break;
                }
                let session = detect_session(config);
                let hb = AgentToServer::Heartbeat {
                    active_user: session.active_user,
                    is_locked: session.is_locked,
                };
                if let Err(err) = send_agent_message(&mut ws_tx, &hb).await {
                    warn!("Heartbeat gönderilemedi: {err}");
                    break;
                }
                // Sunucunun canlı olduğunu doğrulamak için WebSocket Ping gönder (otomatik Pong döner)
                if ws_tx.send(Message::Ping(Vec::new().into())).await.is_err() {
                    warn!("WebSocket Ping gönderilemedi, bağlantı kapatılıyor.");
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
                last_server_activity = tokio::time::Instant::now();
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
                                    audio_player: None,
                                });
                            }
                            Ok(ServerToAgent::VoiceStart {
                                session_id,
                                sample_rate,
                                channels,
                                chime,
                                playback_mode,
                                title,
                            }) => {
                                let session = detect_session(config);
                                voice_player.start(
                                    session_id.clone(),
                                    sample_rate,
                                    channels,
                                    chime,
                                    &session,
                                );
                                // Varsa önceki canlı anons penceresini kapat
                                if let Ok(mut guard) = live_voice_popup_cancel.lock() {
                                    if let Some((_, prev_tx)) = guard.take() {
                                        let _ = prev_tx.send(());
                                    }
                                }
                                if playback_mode == AudioPlaybackMode::Player {
                                    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
                                    if let Ok(mut guard) = live_voice_popup_cancel.lock() {
                                        *guard = Some((session_id.clone(), cancel_tx));
                                    }
                                    let popup_bin = config.popup_bin.clone();
                                    let vp = voice_player.clone();
                                    let sid = session_id.clone();
                                    let live_title = title
                                        .filter(|t| !t.trim().is_empty())
                                        .unwrap_or_else(|| "Canlı Sesli Anons".to_string());
                                    tokio::spawn(async move {
                                        let input = PopupInput {
                                            announcement_id: sid.clone(),
                                            body: String::new(),
                                            reply_type: ReplyType::AckOnly,
                                            important: true,
                                            quick_replies: Vec::new(),
                                            timeout_secs: 0,
                                            audio_player: Some(AudioPlayerSpec {
                                                title: live_title,
                                                subtitle: None,
                                                mode: AudioPlayerKind::Live {
                                                    session_id: sid.clone(),
                                                },
                                            }),
                                        };
                                        let runner = ProcessPopupRunner::new(popup_bin);
                                        if runner.run_cancellable(input, session, cancel_rx).await.is_some() {
                                            // Öğretmen "Sesi Kapat" düğmesine bastı -> yerel sesi sustur
                                            vp.stop(&sid);
                                        }
                                    });
                                }
                            }
                            Ok(ServerToAgent::VoiceStop { session_id }) => {
                                voice_player.stop(&session_id);
                                if let Ok(mut guard) = live_voice_popup_cancel.lock() {
                                    if let Some((active_sid, tx)) = guard.take() {
                                        if active_sid == session_id {
                                            let _ = tx.send(());
                                        } else {
                                            *guard = Some((active_sid, tx));
                                        }
                                    }
                                }
                            }
                            Ok(ServerToAgent::PlayAudioClip {
                                clip_id,
                                download_path,
                                sha256,
                                chime,
                                playback_mode,
                                title,
                            }) => {
                                let server_url = config.server_url.clone();
                                let token = config.token.clone();
                                let vp = voice_player.clone();
                                let popup_bin = config.popup_bin.clone();
                                let session = detect_session(config);
                                tokio::spawn(async move {
                                    crate::file_receiver::download_and_play_audio_clip(
                                        server_url,
                                        token,
                                        clip_id,
                                        download_path,
                                        sha256,
                                        chime,
                                        playback_mode,
                                        title,
                                        popup_bin,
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
                            Ok(ServerToAgent::SignageSync(cfg)) => {
                                info!(
                                    posters = cfg.lockscreen_posters.len(),
                                    schedules = cfg.break_schedules.len(),
                                    media = cfg.break_media.len(),
                                    tickers = cfg.tickers.len(),
                                    "Sunucudan pano & teneffüs yapılandırması alındı"
                                );
                                let _ = signage_tx.send(*cfg);
                            }
                            Ok(ServerToAgent::DeviceControl {
                                command_id,
                                action,
                                delay_secs,
                                message,
                            }) => {
                                let dc = device_control.clone();
                                let session = detect_session(config);
                                let tx = outgoing_tx.clone();
                                tokio::spawn(async move {
                                    let res = dc.execute(action, delay_secs, message, session).await;
                                    let _ = tx.send(AgentToServer::DeviceControlResult {
                                        command_id,
                                        action,
                                        ok: res.is_ok(),
                                        error: res.err(),
                                    });
                                });
                            }
                            Ok(ServerToAgent::SendWol {
                                request_id,
                                target_board_id,
                                mac_address,
                                broadcast_ip,
                            }) => {
                                let tx = outgoing_tx.clone();
                                tokio::spawn(async move {
                                    let res =
                                        send_local_wol(&mac_address, broadcast_ip.as_deref()).await;
                                    let _ = tx.send(AgentToServer::WolRelayResult {
                                        request_id,
                                        target_board_id,
                                        ok: res.is_ok(),
                                        error: res.err(),
                                    });
                                });
                            }
                            Ok(ServerToAgent::StartVnc {
                                session_id,
                                view_only,
                            }) => {
                                let session = detect_session(config);
                                vnc_manager.start_session(
                                    session_id,
                                    view_only,
                                    config.server_url.clone(),
                                    config.token.clone(),
                                    config.vnc_addr.clone(),
                                    session,
                                    outgoing_tx.clone(),
                                );
                            }
                            Ok(ServerToAgent::StopVnc { session_id }) => {
                                vnc_manager.stop_session(&session_id);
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
