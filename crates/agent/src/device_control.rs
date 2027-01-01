//! Tahta üzerinde uzaktan güç ve oturum kontrolü komutlarının (Linux & Windows) yürütülmesi.

use crate::session::SessionInfo;
use protocol::DeviceControlAction;
#[cfg(target_os = "linux")]
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use tokio::task::JoinHandle;
use tracing::info;
#[cfg(target_os = "linux")]
use tracing::warn;

/// Linux'ta saniye hassasiyetli gecikmeli kapatma/yeniden başlatma görevini iptal edilebilir tutar.
#[derive(Clone, Default)]
pub struct DeviceControlManager {
    #[cfg(target_os = "linux")]
    pending_power_task: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl DeviceControlManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn execute(
        &self,
        action: DeviceControlAction,
        delay_secs: u32,
        message: Option<String>,
        session: SessionInfo,
    ) -> Result<(), String> {
        info!(?action, delay_secs, "Cihaz kontrol komutu yürütülüyor");

        #[cfg(target_os = "linux")]
        {
            self.execute_linux(action, delay_secs, message, session)
                .await
        }

        #[cfg(target_os = "windows")]
        {
            let _ = session;
            self.execute_windows(action, delay_secs, message).await
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (action, delay_secs, message, session);
            Err("Bu işletim sisteminde uzaktan cihaz kontrolü desteklenmiyor.".to_string())
        }
    }

    #[cfg(target_os = "linux")]
    async fn execute_linux(
        &self,
        action: DeviceControlAction,
        delay_secs: u32,
        message: Option<String>,
        session: SessionInfo,
    ) -> Result<(), String> {
        use tokio::process::Command;

        match action {
            DeviceControlAction::CancelShutdown => {
                if let Ok(mut guard) = self.pending_power_task.lock() {
                    if let Some(handle) = guard.take() {
                        handle.abort();
                    }
                }
                let _ = Command::new("shutdown").arg("-c").status().await;
                Ok(())
            }
            DeviceControlAction::Shutdown | DeviceControlAction::Reboot => {
                if let Ok(mut guard) = self.pending_power_task.lock() {
                    if let Some(handle) = guard.take() {
                        handle.abort();
                    }
                }
                let is_reboot = matches!(action, DeviceControlAction::Reboot);
                if delay_secs == 0 {
                    let arg = if is_reboot { "reboot" } else { "poweroff" };
                    let status = Command::new("systemctl")
                        .arg(arg)
                        .status()
                        .await
                        .map_err(|e| format!("systemctl {arg} çalıştırılamadı: {e}"))?;
                    if status.success() {
                        Ok(())
                    } else {
                        Err(format!("systemctl {arg} hata koduyla döndü: {status}"))
                    }
                } else {
                    if let Some(ref msg) = message {
                        let _ = Command::new("wall").arg(msg).status().await;
                    }
                    let handle = tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_secs(delay_secs as u64)).await;
                        let arg = if is_reboot { "reboot" } else { "poweroff" };
                        if let Err(err) = Command::new("systemctl").arg(arg).status().await {
                            warn!("Zamanlanmış systemctl {arg} başarısız: {err}");
                        }
                    });
                    if let Ok(mut guard) = self.pending_power_task.lock() {
                        *guard = Some(handle);
                    }
                    Ok(())
                }
            }
            DeviceControlAction::LockScreen => {
                let status = Command::new("loginctl")
                    .arg("lock-sessions")
                    .status()
                    .await
                    .map_err(|e| format!("loginctl lock-sessions çalıştırılamadı: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("Ekran kilitlenemedi (çıkış: {status})"))
                }
            }
            DeviceControlAction::Logout => {
                let Some(user) = session.active_user.as_deref() else {
                    return Err("Kapatılacak aktif kullanıcı oturumu bulunamadı.".to_string());
                };
                let status = Command::new("loginctl")
                    .args(["terminate-user", user])
                    .status()
                    .await
                    .map_err(|e| format!("loginctl terminate-user çalıştırılamadı: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("Oturum kapatılamadı (çıkış: {status})"))
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    async fn execute_windows(
        &self,
        action: DeviceControlAction,
        delay_secs: u32,
        message: Option<String>,
    ) -> Result<(), String> {
        use tokio::process::Command;

        match action {
            DeviceControlAction::Shutdown => {
                let mut cmd = Command::new("shutdown");
                cmd.args(["/s", "/f", "/t", &delay_secs.to_string()]);
                if let Some(msg) = message {
                    cmd.args(["/c", &msg]);
                }
                run_cmd(cmd, "Windows kapatma komutu").await
            }
            DeviceControlAction::Reboot => {
                let mut cmd = Command::new("shutdown");
                cmd.args(["/r", "/f", "/t", &delay_secs.to_string()]);
                if let Some(msg) = message {
                    cmd.args(["/c", &msg]);
                }
                run_cmd(cmd, "Windows yeniden başlatma komutu").await
            }
            DeviceControlAction::CancelShutdown => {
                let mut cmd = Command::new("shutdown");
                cmd.arg("/a");
                run_cmd(cmd, "Windows kapatma iptal komutu").await
            }
            DeviceControlAction::LockScreen => {
                let mut cmd = Command::new("rundll32.exe");
                cmd.arg("user32.dll,LockWorkStation");
                run_cmd(cmd, "Windows ekran kilitleme").await
            }
            DeviceControlAction::Logout => {
                let mut cmd = Command::new("shutdown");
                cmd.arg("/l");
                run_cmd(cmd, "Windows oturum kapatma").await
            }
        }
    }
}

#[cfg(target_os = "windows")]
async fn run_cmd(mut cmd: tokio::process::Command, label: &str) -> Result<(), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
    let status = cmd
        .status()
        .await
        .map_err(|e| format!("{label} çalıştırılamadı: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} başarısız oldu (kod: {status})"))
    }
}
