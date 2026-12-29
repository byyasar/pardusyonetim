//! Tahta ajanı CLI ve ortam değişkeni yapılandırması.

use clap::Parser;
use std::fs;
use std::path::PathBuf;
use uuid::Uuid;

/// Tahta ajanı komut satırı ve ortam değişkeni argümanları.
#[derive(Parser, Debug, Clone)]
#[command(name = "agent", about = "ETAP MYS Tahta Ajanı")]
pub struct CliArgs {
    /// Merkezi sunucu WebSocket adresi.
    #[arg(
        long,
        env = "SERVER_URL",
        default_value = "ws://127.0.0.1:8080/ws/agent"
    )]
    pub server_url: String,

    /// Sunucu yetkilendirme anahtarı (Bearer token).
    #[arg(long, env = "AGENT_TOKEN")]
    pub token: String,

    /// Tahtanın kalıcı benzersiz kimliği (boşsa otomatik tespit edilir).
    #[arg(long, env = "BOARD_ID")]
    pub board_id: Option<String>,

    /// Web panelinde gösterilecek tahta adı (boşsa hostname kullanılır).
    #[arg(long, env = "BOARD_NAME")]
    pub board_name: Option<String>,

    /// Geliştirme/test için öğretmen adını geçersiz kılar.
    #[arg(long, env = "TEACHER_NAME")]
    pub teacher_name: Option<String>,

    /// `popup` ikili dosyasının yolu (boşsa aynı dizindeki `popup` aranır).
    #[arg(long, env = "POPUP_BIN")]
    pub popup_bin: Option<PathBuf>,

    /// Ekran kilitli durumunu simüle eder.
    #[arg(long, default_value_t = false)]
    pub simulate_locked: bool,

    /// Aktif kullanıcı oturumu yok durumunu simüle eder.
    #[arg(long, default_value_t = false)]
    pub simulate_no_session: bool,
}

/// Çözümlenmiş tahta ajanı çalışma zamanı yapılandırması.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub server_url: String,
    pub token: String,
    pub board_id: String,
    pub board_name: String,
    pub hostname: String,
    pub teacher_name_override: Option<String>,
    pub popup_bin: PathBuf,
    pub simulate_locked: bool,
    pub simulate_no_session: bool,
}

impl AgentConfig {
    /// Komut satırı ve ortam değişkenlerinden yapılandırmayı yükler.
    pub fn from_args() -> Self {
        Self::from_cli(CliArgs::parse())
    }

    /// Ayrıştırılmış `CliArgs` örneğinden `AgentConfig` oluşturur.
    pub fn from_cli(args: CliArgs) -> Self {
        let detected_hostname = hostname::get()
            .ok()
            .map(|h| h.to_string_lossy().trim().to_string())
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "etap-board".to_string());

        let board_id = args
            .board_id
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(resolve_or_create_board_id);

        let board_name = args
            .board_name
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| detected_hostname.clone());

        let teacher_name_override = args
            .teacher_name
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let popup_bin = args.popup_bin.unwrap_or_else(resolve_default_popup_bin);

        Self {
            server_url: args.server_url,
            token: args.token,
            board_id,
            board_name,
            hostname: detected_hostname,
            teacher_name_override,
            popup_bin,
            simulate_locked: args.simulate_locked,
            simulate_no_session: args.simulate_no_session,
        }
    }
}

fn resolve_default_popup_bin() -> PathBuf {
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(dir) = exe_path.parent() {
            let sibling = dir.join("popup");
            if sibling.exists() {
                return sibling;
            }
        }
    }
    PathBuf::from("popup")
}

fn resolve_or_create_board_id() -> String {
    #[cfg(target_os = "linux")]
    {
        if let Ok(machine_id) = fs::read_to_string("/etc/machine-id") {
            let trimmed = machine_id.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }

    let id_path = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".config").join("etap-mys").join("board-id"))
        .unwrap_or_else(|| std::env::temp_dir().join("etap-mys-board-id"));

    if let Ok(existing) = fs::read_to_string(&id_path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }

    let new_id = Uuid::new_v4().to_string();
    if let Some(parent) = id_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&id_path, &new_id);
    new_id
}
