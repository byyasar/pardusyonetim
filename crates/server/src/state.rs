//! Merkezi sunucu uygulama durumu, bağlı ajan kayıt defteri, canlı ses oturumu ve UI yayın kanalı.

use crate::auth::SessionStore;
use crate::config::Config;
use crate::db::Db;
use axum::body::Bytes;
use chrono::Utc;
use protocol::{
    ManualBreakOverride, ScreenshotMeta, ServerToAgent, SignageBoardStatus, UiEvent, VoiceState,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch, RwLock};
use uuid::Uuid;

/// Ajan başına bekleyen en fazla canlı ses paketi (32 × 40 ms ≈ 1.28 sn).
pub const AGENT_AUDIO_CHANNEL_CAPACITY: usize = 32;
const MAX_STORED_CLIPS: usize = 20;
const MAX_STORED_TRANSFERS: usize = 25;

/// Sunucuda bellek içi önbellekte tutulan son tahta ekran görüntüsü.
#[derive(Debug, Clone)]
pub struct CachedScreenshot {
    pub meta: ScreenshotMeta,
    pub jpeg: Option<Bytes>,
}

/// Sunucuda saklanan WAV ses kaydı.
#[derive(Debug, Clone)]
pub struct StoredAudioClip {
    pub id: String,
    pub name: String,
    pub sha256: String,
    pub size_bytes: usize,
    pub created_by: String,
    pub created_at: String,
    pub data: Bytes,
}

/// Sunucuda geçici saklanan masaüstü dosya aktarımı kaydı.
#[derive(Debug, Clone)]
pub struct StoredFileTransfer {
    pub transfer_id: String,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: usize,
    pub path: PathBuf,
    pub created_by: String,
    pub created_at: String,
}

/// Bağlı bir tahta ajanının WebSocket kontrol + ses gönderim kanalları ve benzersiz bağlantı kimliği.
#[derive(Debug, Clone)]
pub struct AgentConnection {
    pub conn_id: Uuid,
    pub tx: mpsc::UnboundedSender<ServerToAgent>,
    pub audio_tx: mpsc::Sender<Bytes>,
}

/// Sunucuda o an sürmekte olan tekil canlı sesli anons oturumu.
struct ActiveVoiceSession {
    session_id: String,
    started_by: String,
    board_ids: Vec<String>,
    started_at: String,
    stop_tx: watch::Sender<bool>,
}

impl ActiveVoiceSession {
    fn to_state(&self) -> VoiceState {
        VoiceState {
            active: true,
            session_id: Some(self.session_id.clone()),
            started_by: Some(self.started_by.clone()),
            board_ids: self.board_ids.clone(),
            started_at: Some(self.started_at.clone()),
        }
    }
}

/// Tüm REST ve WebSocket işleyicileri arasında paylaşılan uygulama durumu.
pub struct AppState {
    pub db: Db,
    pub config: Config,
    pub agents: RwLock<HashMap<String, AgentConnection>>,
    pub ui_tx: broadcast::Sender<UiEvent>,
    pub sessions: SessionStore,
    active_voice: RwLock<Option<ActiveVoiceSession>>,
    audio_clips: RwLock<VecDeque<StoredAudioClip>>,
    file_transfers: RwLock<VecDeque<StoredFileTransfer>>,
    screenshots: RwLock<HashMap<String, CachedScreenshot>>,
    screenshot_last_req: RwLock<HashMap<String, Instant>>,
    manual_break_override: RwLock<Option<ManualBreakOverride>>,
    signage_statuses: RwLock<HashMap<String, SignageBoardStatus>>,
    vnc_sessions: RwLock<HashMap<String, crate::vnc::VncBridgeSession>>,
}

impl AppState {
    /// Yeni bir `AppState` örneği oluşturur.
    pub fn new(db: Db, config: Config) -> Self {
        let (ui_tx, _) = broadcast::channel(256);
        Self {
            db,
            config,
            agents: RwLock::new(HashMap::new()),
            ui_tx,
            sessions: SessionStore::new(),
            active_voice: RwLock::new(None),
            audio_clips: RwLock::new(VecDeque::new()),
            file_transfers: RwLock::new(VecDeque::new()),
            screenshots: RwLock::new(HashMap::new()),
            screenshot_last_req: RwLock::new(HashMap::new()),
            manual_break_override: RwLock::new(None),
            signage_statuses: RwLock::new(HashMap::new()),
            vnc_sessions: RwLock::new(HashMap::new()),
        }
    }

    /// Bağlı tüm Web UI istemcilerine canlı olay yayınlar.
    pub fn broadcast_ui(&self, event: UiEvent) {
        let _ = self.ui_tx.send(event);
    }

    /// Tahta ajanını yalnızca kontrol kanalıyla kaydeder (test uyumluluğu için).
    pub async fn register_agent(
        &self,
        board_id: String,
        conn_id: Uuid,
        tx: mpsc::UnboundedSender<ServerToAgent>,
    ) {
        let (audio_tx, _audio_rx) = mpsc::channel(AGENT_AUDIO_CHANNEL_CAPACITY);
        self.register_agent_with_audio(board_id, conn_id, tx, audio_tx)
            .await;
    }

    /// Tahta ajanını hem kontrol hem canlı ses kanalıyla bağlı ajanlar tablosuna kaydeder.
    pub async fn register_agent_with_audio(
        &self,
        board_id: String,
        conn_id: Uuid,
        tx: mpsc::UnboundedSender<ServerToAgent>,
        audio_tx: mpsc::Sender<Bytes>,
    ) {
        self.agents.write().await.insert(
            board_id,
            AgentConnection {
                conn_id,
                tx,
                audio_tx,
            },
        );
    }

    /// Sadece aynı `conn_id` hâlâ kayıtlıysa ajanı tablodan çıkarır.
    /// Hızlı yeniden bağlanma sırasında yeni bağlantının yanlışlıkla silinmesini önler.
    pub async fn unregister_agent_if_matches(&self, board_id: &str, conn_id: Uuid) -> bool {
        let mut agents = self.agents.write().await;
        if let Some(existing) = agents.get(board_id) {
            if existing.conn_id == conn_id {
                agents.remove(board_id);
                return true;
            }
        }
        false
    }

    /// Bir tahtanın aktif WebSocket bağlantısını sonlandırır (varsa).
    pub async fn disconnect_agent(&self, board_id: &str) {
        self.agents.write().await.remove(board_id);
    }

    /// Belirtilen tahtanın şu an aktif bir WebSocket bağlantısı olup olmadığını döndürür.
    pub async fn is_board_online(&self, board_id: &str) -> bool {
        self.agents.read().await.contains_key(board_id)
    }

    /// Şu an çevrimiçi olan tüm tahta kimliklerini döndürür.
    pub async fn online_board_ids(&self) -> Vec<String> {
        self.agents.read().await.keys().cloned().collect()
    }

    /// Bağlı bir tahta ajanına kontrol mesajı gönderir; bağlı değilse `false` döndürür.
    pub async fn send_to_agent(&self, board_id: &str, msg: ServerToAgent) -> bool {
        let sender = self.agents.read().await.get(board_id).map(|c| c.tx.clone());
        match sender {
            Some(tx) => tx.send(msg).is_ok(),
            None => false,
        }
    }

    /// Hedef tahtalara bloklamadan canlı PCM16 ses paketi dağıtır; dolu kanallarda paketi düşürür.
    pub async fn send_audio_to_agents(&self, board_ids: &[String], chunk: Bytes) {
        let agents = self.agents.read().await;
        for board_id in board_ids {
            if let Some(conn) = agents.get(board_id) {
                let _ = conn.audio_tx.try_send(chunk.clone());
            }
        }
    }

    /// Anlık canlı sesli anons durumunu döndürür.
    pub async fn voice_state(&self) -> VoiceState {
        self.active_voice
            .read()
            .await
            .as_ref()
            .map(ActiveVoiceSession::to_state)
            .unwrap_or_default()
    }

    /// Yeni bir canlı sesli anons başlatır; varsa önceki aktif oturumu keser (preemption).
    /// Döndürür: `(session_id, hedeflenen_çevrimiçi_tahtalar, dış_iptal_kanalı)`.
    pub async fn start_voice_session(
        &self,
        started_by: String,
        requested_board_ids: Vec<String>,
        sample_rate: u32,
        chime: bool,
        playback_mode: protocol::AudioPlaybackMode,
    ) -> (String, Vec<String>, watch::Receiver<bool>) {
        // Yinelenen tahta kimliklerini temizle ve yalnızca çevrimiçi olanları hedefle
        let mut seen = HashSet::new();
        let mut target_boards = Vec::new();
        {
            let agents = self.agents.read().await;
            for id in requested_board_ids {
                if seen.insert(id.clone()) && agents.contains_key(&id) {
                    target_boards.push(id);
                }
            }
        }

        let session_id = Uuid::new_v4().to_string();
        let started_at = Utc::now().to_rfc3339();
        let (stop_tx, stop_rx) = watch::channel(false);

        let new_session = ActiveVoiceSession {
            session_id: session_id.clone(),
            started_by,
            board_ids: target_boards.clone(),
            started_at,
            stop_tx,
        };
        let new_state = new_session.to_state();

        let previous = {
            let mut guard = self.active_voice.write().await;
            guard.replace(new_session)
        };

        // Önceki aktif anons varsa anında kes ve eski hedeflere VoiceStop gönder
        if let Some(prev) = previous {
            let _ = prev.stop_tx.send(true);
            for board_id in &prev.board_ids {
                let _ = self
                    .send_to_agent(
                        board_id,
                        ServerToAgent::VoiceStop {
                            session_id: prev.session_id.clone(),
                        },
                    )
                    .await;
            }
        }

        let announcement_title = format!("Canlı Anons — {}", new_state.started_by.as_deref().unwrap_or("Yönetici"));
        // Yeni hedef tahtalara VoiceStart gönder
        for board_id in &target_boards {
            let _ = self
                .send_to_agent(
                    board_id,
                    ServerToAgent::VoiceStart {
                        session_id: session_id.clone(),
                        sample_rate,
                        channels: 1,
                        chime,
                        playback_mode,
                        title: Some(announcement_title.clone()),
                    },
                )
                .await;
        }

        self.broadcast_ui(UiEvent::VoiceStateChanged(new_state));
        (session_id, target_boards, stop_rx)
    }

    /// Aktif canlı sesli anonsu sonlandırır.
    /// `expected_session_id` verilmişse yalnızca o oturum hâlâ aktifse durdurur.
    pub async fn stop_voice_session(&self, expected_session_id: Option<&str>) -> bool {
        let removed = {
            let mut guard = self.active_voice.write().await;
            let should_remove = match (&*guard, expected_session_id) {
                (Some(cur), Some(expected)) => cur.session_id == expected,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if should_remove {
                guard.take()
            } else {
                None
            }
        };

        let Some(prev) = removed else {
            return false;
        };

        let _ = prev.stop_tx.send(true);
        for board_id in &prev.board_ids {
            let _ = self
                .send_to_agent(
                    board_id,
                    ServerToAgent::VoiceStop {
                        session_id: prev.session_id.clone(),
                    },
                )
                .await;
        }
        self.broadcast_ui(UiEvent::VoiceStateChanged(VoiceState::default()));
        true
    }

    /// Yeni WAV ses kaydını bellek önbelleğine ekler (en fazla `MAX_STORED_CLIPS`).
    pub async fn store_audio_clip(&self, clip: StoredAudioClip) {
        let mut clips = self.audio_clips.write().await;
        clips.push_front(clip);
        while clips.len() > MAX_STORED_CLIPS {
            clips.pop_back();
        }
    }

    /// Kimliğe göre saklanan WAV ses kaydını döndürür.
    pub async fn get_audio_clip(&self, clip_id: &str) -> Option<StoredAudioClip> {
        self.audio_clips
            .read()
            .await
            .iter()
            .find(|c| c.id == clip_id)
            .cloned()
    }

    /// Saklanan tüm ses kayıtlarını yeniden eskiye döndürür.
    pub async fn list_audio_clips(&self) -> Vec<StoredAudioClip> {
        self.audio_clips.read().await.iter().cloned().collect()
    }

    /// Kimliğe göre saklanan WAV ses kaydını siler; kayıt bulunup silindiyse `true` döner.
    pub async fn delete_audio_clip(&self, clip_id: &str) -> bool {
        let mut clips = self.audio_clips.write().await;
        if let Some(pos) = clips.iter().position(|c| c.id == clip_id) {
            clips.remove(pos);
            true
        } else {
            false
        }
    }

    /// Masaüstü dosya aktarımı kaydını ekler; sınır aşılırsa en eski geçici dosyayı siler.
    pub async fn store_file_transfer(&self, transfer: StoredFileTransfer) {
        let evicted = {
            let mut transfers = self.file_transfers.write().await;
            transfers.push_front(transfer);
            let mut removed = Vec::new();
            while transfers.len() > MAX_STORED_TRANSFERS {
                if let Some(old) = transfers.pop_back() {
                    removed.push(old.path);
                }
            }
            removed
        };
        for path in evicted {
            let _ = tokio::fs::remove_file(path).await;
        }
    }

    /// Kimliğe göre dosya aktarımı adını ve disk yolunu döndürür.
    pub async fn get_file_transfer_info(&self, transfer_id: &str) -> Option<(String, PathBuf)> {
        self.file_transfers
            .read()
            .await
            .iter()
            .find(|t| t.transfer_id == transfer_id)
            .map(|t| (t.file_name.clone(), t.path.clone()))
    }

    /// Tahta başına aşırı sık ekran görüntüsü isteğini engeller (1 sn debounce; `force` atlar).
    pub async fn allow_screenshot_request(&self, board_id: &str, force: bool) -> bool {
        let now = Instant::now();
        let mut map = self.screenshot_last_req.write().await;
        if !force {
            if let Some(prev) = map.get(board_id) {
                if now.duration_since(*prev) < Duration::from_secs(1) {
                    return false;
                }
            }
        }
        map.insert(board_id.to_string(), now);
        true
    }

    /// Tahtadan gelen son ekran görüntüsü karesini önbelleğe kaydeder.
    pub async fn store_screenshot(&self, board_id: String, meta: ScreenshotMeta, jpeg: Option<Bytes>) {
        self.screenshots
            .write()
            .await
            .insert(board_id, CachedScreenshot { meta, jpeg });
    }

    /// Belirtilen tahtanın önbellekteki son ekran görüntüsünü döndürür.
    pub async fn get_screenshot(&self, board_id: &str) -> Option<CachedScreenshot> {
        self.screenshots.read().await.get(board_id).cloned()
    }

    /// Önbellekteki tüm ekran görüntüsü üst verilerini döndürür.
    pub async fn list_screenshot_metas(&self) -> Vec<ScreenshotMeta> {
        self.screenshots
            .read()
            .await
            .values()
            .map(|c| c.meta.clone())
            .collect()
    }

    /// Aktif manuel teneffüs geçersiz kılma durumunu döndürür (süresi dolmuşsa temizler).
    pub async fn get_manual_break_override(&self) -> Option<ManualBreakOverride> {
        let current = self.manual_break_override.read().await.clone();
        if let Some(ref ov) = current {
            if !ov.active {
                return None;
            }
            if let Ok(ends) = chrono::DateTime::parse_from_rfc3339(&ov.ends_at_utc) {
                if Utc::now() >= ends.with_timezone(&Utc) {
                    *self.manual_break_override.write().await = None;
                    return None;
                }
            }
        }
        current
    }

    /// Manuel teneffüs geçersiz kılma durumunu ayarlar veya temizler.
    pub async fn set_manual_break_override(&self, ov: Option<ManualBreakOverride>) {
        *self.manual_break_override.write().await = ov;
    }

    /// Bir tahtanın son bildirdiği pano durumunu kaydeder.
    pub async fn update_signage_status(&self, status: SignageBoardStatus) {
        self.signage_statuses
            .write()
            .await
            .insert(status.board_id.clone(), status);
    }

    /// Tüm tahtaların son pano durumlarını döndürür.
    pub async fn list_signage_statuses(&self) -> Vec<SignageBoardStatus> {
        self.signage_statuses.read().await.values().cloned().collect()
    }

    /// Belirli bir bağlı tahtaya güncel pano & teneffüs yapılandırmasını gönderir.
    pub async fn sync_signage_to_board(&self, board_id: &str) {
        let board_group_id = self
            .db
            .get_board(board_id)
            .await
            .ok()
            .flatten()
            .and_then(|b| b.group_id);
        let manual = self.get_manual_break_override().await;
        if let Ok(cfg) = self
            .db
            .build_board_signage_config(board_id, board_group_id.as_deref(), manual)
            .await
        {
            let _ = self
                .send_to_agent(board_id, ServerToAgent::SignageSync(Box::new(cfg)))
                .await;
        }
    }

    /// Bağlı tüm tahtalara güncel pano & teneffüs yapılandırmasını yayınlar.
    pub async fn sync_signage_to_all_agents(&self) {
        let board_ids: Vec<String> = self.agents.read().await.keys().cloned().collect();
        for board_id in board_ids {
            self.sync_signage_to_board(&board_id).await;
        }
        self.broadcast_ui(UiEvent::SignageUpdated);
    }

    /// Yeni bir tek kullanımlık VNC köprü oturumu kaydeder.
    pub async fn register_vnc_session(&self, session_id: String, board_id: String) {
        self.vnc_sessions
            .write()
            .await
            .insert(session_id, crate::vnc::VncBridgeSession::new(board_id));
    }

    /// VNC oturumunun tarayıcı (UI) ucunu devralır (yalnızca bir kez başarılı olur).
    pub async fn claim_vnc_ui(&self, session_id: &str) -> Option<crate::vnc::VncEndpointChannels> {
        let mut sessions = self.vnc_sessions.write().await;
        sessions.get_mut(session_id)?.claim_ui()
    }

    /// VNC oturumunun ajan ters tünel ucunu devralır (yalnızca bir kez başarılı olur).
    pub async fn claim_vnc_agent(
        &self,
        session_id: &str,
    ) -> Option<crate::vnc::VncEndpointChannels> {
        let mut sessions = self.vnc_sessions.write().await;
        sessions.get_mut(session_id)?.claim_agent()
    }

    /// Ajan VNC hatası bildirdiğinde bekleyen UI ucuna hatayı iletip oturumu sonlandırır.
    pub async fn fail_vnc_session(&self, session_id: &str, error: String) {
        let mut sessions = self.vnc_sessions.write().await;
        if let Some(session) = sessions.get_mut(session_id) {
            session.failed_error = Some(error.clone());
            session.signal_close(error);
            if session.ui_claimed {
                sessions.remove(session_id);
            }
        }
    }

    /// Oturum UI bağlanmadan önce ajan hatasıyla düştüyse hata mesajını döndürür.
    pub async fn get_vnc_failed_error(&self, session_id: &str) -> Option<String> {
        self.vnc_sessions
            .read()
            .await
            .get(session_id)
            .and_then(|s| s.failed_error.clone())
    }

    /// VNC oturumunu tablodan siler.
    pub async fn remove_vnc_session(&self, session_id: &str) {
        self.vnc_sessions.write().await.remove(session_id);
    }

    /// 30 sn içinde her iki ucu da bağlanmamış VNC oturumunu zaman aşımıyla temizler.
    pub async fn expire_unpaired_vnc_session(&self, session_id: &str) -> bool {
        let mut sessions = self.vnc_sessions.write().await;
        let should_remove = sessions
            .get(session_id)
            .map(|s| !s.both_claimed())
            .unwrap_or(false);
        if should_remove {
            if let Some(session) = sessions.remove(session_id) {
                session.signal_close("VNC bağlantı zaman aşımı.".to_string());
            }
            true
        } else {
            false
        }
    }
}
