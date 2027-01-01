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

    /// Windows (veya harici VNC sunucusu) için yerel VNC TCP adresi.
    #[arg(long, env = "VNC_ADDR", default_value = "127.0.0.1:5900")]
    pub vnc_addr: String,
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
    pub vnc_addr: String,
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
        let server_url = load_persisted_server_url().unwrap_or(args.server_url);

        Self {
            server_url,
            token: args.token,
            board_id,
            board_name,
            hostname: detected_hostname,
            teacher_name_override,
            popup_bin,
            simulate_locked: args.simulate_locked,
            simulate_no_session: args.simulate_no_session,
            vnc_addr: args.vnc_addr,
        }
    }
}

/// Kullanıcının girdiği IP/adres bilgisini geçerli `ws://.../ws/agent` biçimine dönüştürür.
pub fn normalize_server_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Sunucu adresi boş olamaz.".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Sunucu adresi boşluk içeremez.".to_string());
    }

    let with_scheme = if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        format!("ws://{trimmed}")
    };

    let (scheme, rest) = if let Some(r) = with_scheme.strip_prefix("wss://") {
        ("wss://", r)
    } else if let Some(r) = with_scheme.strip_prefix("ws://") {
        ("ws://", r)
    } else {
        return Err("Geçersiz sunucu adresi.".to_string());
    };

    let (host_port, path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (rest, "/ws/agent".to_string()),
    };

    if host_port.is_empty() {
        return Err("Geçersiz Ana PC adresi.".to_string());
    }

    let host_with_port = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{host_port}:8080")
    };

    let final_path = if path == "/" || path.is_empty() {
        "/ws/agent".to_string()
    } else {
        path
    };

    Ok(format!("{scheme}{host_with_port}{final_path}"))
}

#[cfg(not(target_os = "linux"))]
fn windows_server_conf_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("etap-mys-server.conf")))
}

/// Windows/macOS'ta yerel `etap-mys-server.conf` dosyasına kaydedilmiş sunucu adresini okur.
/// (Linux'ta `systemd` doğrudan `/etc/etap-mys/agent.env` dosyasını ortam değişkeni olarak yükler.)
pub fn load_persisted_server_url() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        None
    }

    #[cfg(not(target_os = "linux"))]
    {
        let path = windows_server_conf_path()?;
        let content = fs::read_to_string(path).ok()?;
        let trimmed = content.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

/// Yeni Ana PC (sunucu) adresini platformun kalıcı yapılandırma dosyasına yazar.
pub fn persist_server_url(new_url: &str) -> Result<PathBuf, String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;

        let env_path = PathBuf::from("/etc/etap-mys/agent.env");
        if let Some(parent) = env_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Yapılandırma dizini oluşturulamadı: {e}"))?;
        }
        let existing = fs::read_to_string(&env_path).unwrap_or_default();
        let mut found = false;
        let mut lines: Vec<String> = existing
            .lines()
            .map(|line| {
                if line.trim_start().starts_with("SERVER_URL=") {
                    found = true;
                    format!("SERVER_URL={new_url}")
                } else {
                    line.to_string()
                }
            })
            .collect();
        if !found {
            lines.push(format!("SERVER_URL={new_url}"));
        }
        let mut content = lines.join("\n");
        content.push('\n');
        fs::write(&env_path, content)
            .map_err(|e| format!("/etc/etap-mys/agent.env yazılamadı: {e}"))?;
        let _ = fs::set_permissions(&env_path, fs::Permissions::from_mode(0o600));
        Ok(env_path)
    }

    #[cfg(not(target_os = "linux"))]
    {
        let path = windows_server_conf_path()
            .ok_or_else(|| "Yapılandırma dosyası yolu çözülemedi".to_string())?;
        fs::write(&path, format!("{new_url}\n"))
            .map_err(|e| format!("Sunucu ayar dosyası yazılamadı: {e}"))?;
        Ok(path)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_server_url() {
        assert_eq!(
            normalize_server_url("192.168.1.133").unwrap(),
            "ws://192.168.1.133:8080/ws/agent"
        );
        assert_eq!(
            normalize_server_url("192.168.1.133:9000").unwrap(),
            "ws://192.168.1.133:9000/ws/agent"
        );
        assert_eq!(
            normalize_server_url("http://192.168.1.133:8080").unwrap(),
            "ws://192.168.1.133:8080/ws/agent"
        );
        assert_eq!(
            normalize_server_url("https://mys.okul.local").unwrap(),
            "wss://mys.okul.local:8080/ws/agent"
        );
        assert_eq!(
            normalize_server_url("ws://10.0.0.5:8080/ws/agent").unwrap(),
            "ws://10.0.0.5:8080/ws/agent"
        );
        assert!(normalize_server_url("   ").is_err());
    }
}
