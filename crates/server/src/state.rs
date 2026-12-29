//! Merkezi sunucu uygulama durumu, bağlı ajan kayıt defteri ve UI yayın kanalı.

use crate::auth::SessionStore;
use crate::config::Config;
use crate::db::Db;
use protocol::{ServerToAgent, UiEvent};
use std::collections::HashMap;
use tokio::sync::{broadcast, mpsc, RwLock};
use uuid::Uuid;

/// Bağlı bir tahta ajanının WebSocket gönderim kanalı ve benzersiz bağlantı kimliği.
#[derive(Debug, Clone)]
pub struct AgentConnection {
    pub conn_id: Uuid,
    pub tx: mpsc::UnboundedSender<ServerToAgent>,
}

/// Tüm REST ve WebSocket işleyicileri arasında paylaşılan uygulama durumu.
pub struct AppState {
    pub db: Db,
    pub config: Config,
    pub agents: RwLock<HashMap<String, AgentConnection>>,
    pub ui_tx: broadcast::Sender<UiEvent>,
    pub sessions: SessionStore,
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
        }
    }

    /// Bağlı tüm Web UI istemcilerine canlı olay yayınlar.
    pub fn broadcast_ui(&self, event: UiEvent) {
        let _ = self.ui_tx.send(event);
    }

    /// Tahta ajanını bağlı ajanlar tablosuna kaydeder.
    pub async fn register_agent(
        &self,
        board_id: String,
        conn_id: Uuid,
        tx: mpsc::UnboundedSender<ServerToAgent>,
    ) {
        self.agents
            .write()
            .await
            .insert(board_id, AgentConnection { conn_id, tx });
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

    /// Bağlı bir tahta ajanına mesaj gönderir; bağlı değilse `false` döndürür.
    pub async fn send_to_agent(&self, board_id: &str, msg: ServerToAgent) -> bool {
        let sender = self.agents.read().await.get(board_id).map(|c| c.tx.clone());
        match sender {
            Some(tx) => tx.send(msg).is_ok(),
            None => false,
        }
    }
}
