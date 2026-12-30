//! Sunucu yapılandırma yönetimi (ortam değişkenleri ve güvenli varsayılanlar).

use std::env;
use std::path::PathBuf;
use tracing::warn;
use uuid::Uuid;

/// Merkezi sunucu çalışma zamanı yapılandırması.
#[derive(Debug, Clone)]
pub struct Config {
    pub bind_addr: String,
    pub database_url: String,
    pub agent_token: String,
    pub admin_user: String,
    pub admin_password: String,
    pub cookie_secure: bool,
    pub updates_dir: PathBuf,
}

impl Config {
    /// Ortam değişkenlerinden sunucu yapılandırmasını okur.
    /// `AGENT_TOKEN` veya `ADMIN_PASSWORD` tanımlı değilse geçici rastgele değer üretir ve uyarı basar.
    pub fn from_env() -> Self {
        let bind_addr = env::var("BIND_ADDR")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());

        let database_url = env::var("DATABASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "sqlite://etap_mys.db".to_string());

        let agent_token = match env::var("AGENT_TOKEN")
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            Some(token) => token,
            None => {
                let generated = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
                warn!(
                    "AGENT_TOKEN ortam değişkeni ayarlanmamış! Geçici ajan token'ı üretildi: {}",
                    generated
                );
                generated
            }
        };

        let admin_user = env::var("ADMIN_USER")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "admin".to_string());

        let admin_password = match env::var("ADMIN_PASSWORD")
            .ok()
            .filter(|v| !v.trim().is_empty())
        {
            Some(pw) => pw,
            None => {
                let generated = Uuid::new_v4().simple().to_string()[..16].to_string();
                warn!(
                    "ADMIN_PASSWORD ortam değişkeni ayarlanmamış! Geçici yönetici şifresi ({} için): {}",
                    admin_user, generated
                );
                generated
            }
        };

        let cookie_secure = env::var("COOKIE_SECURE")
            .ok()
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);

        let updates_dir = env::var("UPDATES_DIR")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("updates"));

        Self {
            bind_addr,
            database_url,
            agent_token,
            admin_user,
            admin_password,
            cookie_secure,
            updates_dir,
        }
    }
}
