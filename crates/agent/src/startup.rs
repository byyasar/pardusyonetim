//! İşletim sistemi açılışında ajanın otomatik başlamasını sağlama (Windows Run kaydı).
//!
//! Linux (Pardus ETAP) tarafında `etap-mys-agent.service` systemd birimi `.deb` kurulumunda
//! zaten `systemctl enable` ile etkinleştirilir. Windows tarafında ise ajan her başlatıldığında
//! kendi yolunu `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` altına sessizce kaydeder.

use crate::config::AgentConfig;
use std::path::Path;

/// Windows `Run` kayıt defteri anahtarı için eksiksiz komut satırı oluşturur.
pub fn build_windows_run_command(
    exe_path: &Path,
    server_url: &str,
    token: &str,
    popup_bin: &Path,
) -> String {
    let exe = exe_path.to_string_lossy();
    let popup = popup_bin.to_string_lossy();
    format!(
        "\"{exe}\" --server-url \"{server_url}\" --token \"{token}\" --popup-bin \"{popup}\""
    )
}

/// Windows üzerinde ajanın sistem açılışında otomatik başlamasını garanti altına alır.
pub fn ensure_autostart(config: &AgentConfig) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        use tracing::{info, warn};

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };
        let popup_path = if config.popup_bin.is_absolute() {
            config.popup_bin.clone()
        } else {
            exe_path
                .parent()
                .map(|d| d.join(&config.popup_bin))
                .unwrap_or_else(|| config.popup_bin.clone())
        };

        let cmd_value = build_windows_run_command(
            &exe_path,
            &config.server_url,
            &config.token,
            &popup_path,
        );

        match Command::new("reg.exe")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "EtapMysAgent",
                "/t",
                "REG_SZ",
                "/d",
                &cmd_value,
                "/f",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(out) if out.status.success() => {
                info!("Windows otomatik başlangıç kaydı (HKCU Run) güncellendi");
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                warn!("Windows otomatik başlangıç kaydı yazılamadı: {}", err.trim());
            }
            Err(err) => {
                warn!("reg.exe çalıştırılamadı: {err}");
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = config;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_build_windows_run_command() {
        let cmd = build_windows_run_command(
            &PathBuf::from(r"C:\etap-mys\etap-mys-agent.exe"),
            "ws://192.168.1.169:8080/ws/agent",
            "etap-test-token",
            &PathBuf::from(r"C:\etap-mys\etap-mys-popup.exe"),
        );
        assert_eq!(
            cmd,
            "\"C:\\etap-mys\\etap-mys-agent.exe\" --server-url \"ws://192.168.1.169:8080/ws/agent\" --token \"etap-test-token\" --popup-bin \"C:\\etap-mys\\etap-mys-popup.exe\""
        );
    }
}
