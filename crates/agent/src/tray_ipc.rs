//! Linux `systemd` root servisi ile kullanıcı oturumundaki `--tray-only` ikonu arasındaki dosya tabanlı IPC.

use crate::tray::{TrayCommand, TraySnapshot};
use std::path::Path;

pub const RUNTIME_DIR: &str = "/run/etap-mys";
pub const STATUS_FILE: &str = "/run/etap-mys/status.json";
pub const CMD_DIR: &str = "/run/etap-mys/cmd";

/// Root servisinin anlık bağlantı/güncelleme durumunu `/run/etap-mys/status.json` dosyasına yazar.
#[cfg(target_os = "linux")]
pub fn write_status_snapshot(snap: &TraySnapshot) {
    use std::os::unix::fs::PermissionsExt;

    let _ = std::fs::create_dir_all(RUNTIME_DIR);
    let _ = std::fs::set_permissions(RUNTIME_DIR, std::fs::Permissions::from_mode(0o755));
    let _ = std::fs::create_dir_all(CMD_DIR);
    // Sticky bit + 01777: oturumdaki normal kullanıcı sadece kendi komut dosyasını oluşturabilir
    let _ = std::fs::set_permissions(CMD_DIR, std::fs::Permissions::from_mode(0o1777));

    if let Ok(json) = serde_json::to_vec(snap) {
        let tmp = format!("{STATUS_FILE}.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::rename(&tmp, STATUS_FILE);
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn write_status_snapshot(_snap: &TraySnapshot) {}

/// `--tray-only` sürecinin `/run/etap-mys/status.json` dosyasını okumasını sağlar.
#[cfg(target_os = "linux")]
pub fn read_status_snapshot() -> Option<TraySnapshot> {
    let raw = std::fs::read(STATUS_FILE).ok()?;
    serde_json::from_slice::<TraySnapshot>(&raw).ok()
}

/// `--tray-only` sürecinden root servisine tek seferlik komut dosyası bırakır.
#[cfg(target_os = "linux")]
pub fn send_ipc_command(cmd: TrayCommand) {
    let name = match cmd {
        TrayCommand::CheckUpdate => "check",
        TrayCommand::ApplyUpdate => "apply",
        TrayCommand::Quit => return,
    };
    let path = Path::new(CMD_DIR).join(format!("{name}-{}", uuid::Uuid::new_v4().simple()));
    let _ = std::fs::write(path, name);
}

/// Root servisi tarafından `/run/etap-mys/cmd/` içindeki bekleyen ilk komutu okuyup siler.
#[cfg(target_os = "linux")]
pub fn poll_ipc_command() -> Option<TrayCommand> {
    let entries = std::fs::read_dir(CMD_DIR).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let content = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::remove_file(&path);
        match content.trim() {
            "check" => return Some(TrayCommand::CheckUpdate),
            "apply" => return Some(TrayCommand::ApplyUpdate),
            _ => {}
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn poll_ipc_command() -> Option<TrayCommand> {
    let _ = (Path::new(RUNTIME_DIR), STATUS_FILE, CMD_DIR);
    None
}
