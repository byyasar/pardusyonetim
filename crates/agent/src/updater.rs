//! Sunucudan otomatik güncelleme (OTA) kontrolü, SHA-256 doğrulama ve uygulama.

use protocol::{semver_is_newer, UpdateCheckResponse};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tracing::info;

/// Mevcut platformun sunucu manifest anahtarını döndürür.
pub fn current_platform_key() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-amd64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64")
    )))]
    {
        "other"
    }
}

/// WebSocket URL'sinden (`ws://host:port/ws/agent` veya `wss://...`) HTTP taban adresini türetir.
pub fn ws_url_to_http_base(ws_url: &str) -> Option<String> {
    let trimmed = ws_url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        ("https://", r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        ("http://", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https://", r)
    } else {
        let r = trimmed.strip_prefix("http://")?;
        ("http://", r)
    };

    let authority = rest.split('/').next()?;
    if authority.is_empty() {
        return None;
    }
    Some(format!("{scheme}{authority}"))
}

/// Bayt dizisinin küçük harfli SHA-256 hex özetini hesaplar.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Sunucudan mevcut platform için daha yeni bir sürüm olup olmadığını kontrol eder.
pub async fn check_for_update(
    server_ws_url: &str,
    token: &str,
    current_version: &str,
) -> Result<Option<UpdateCheckResponse>, String> {
    let base = ws_url_to_http_base(server_ws_url)
        .ok_or_else(|| "Sunucu WebSocket adresi HTTP adresine çevrilemedi".to_string())?;
    let platform = current_platform_key();
    let url = format!("{base}/api/agent/update/check?platform={platform}");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))?;

    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("Güncelleme kontrol isteği başarısız: {e}"))?;

    if resp.status() == reqwest::StatusCode::NO_CONTENT
        || resp.status() == reqwest::StatusCode::NOT_FOUND
    {
        return Ok(None);
    }

    if !resp.status().is_success() {
        return Err(format!("Sunucu hata kodu döndürdü: {}", resp.status()));
    }

    let info: UpdateCheckResponse = resp
        .json()
        .await
        .map_err(|e| format!("Güncelleme yanıtı ayrıştırılamadı: {e}"))?;

    if semver_is_newer(current_version, &info.latest_version) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

/// Güncelleme paketini indirir, SHA-256 doğrulamasını yapar ve geçici dosyaya kaydeder.
pub async fn download_and_verify_update(
    server_ws_url: &str,
    token: &str,
    update: &UpdateCheckResponse,
) -> Result<PathBuf, String> {
    let base = ws_url_to_http_base(server_ws_url)
        .ok_or_else(|| "Sunucu HTTP adresi çözülemedi".to_string())?;
    let url = format!("{base}{}", update.download_path);

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))?;

    info!(version = %update.latest_version, url = %url, "Güncelleme indiriliyor");
    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("Güncelleme indirilemedi: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("İndirme başarısız (HTTP {})", resp.status()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("İndirme gövdesi okunamadı: {e}"))?;

    let actual_sha = sha256_hex(&bytes);
    let expected_sha = update.sha256.trim().to_ascii_lowercase();
    if !expected_sha.is_empty() && actual_sha != expected_sha {
        return Err(format!(
            "SHA-256 doğrulama hatası (beklenen: {expected_sha}, gelen: {actual_sha})"
        ));
    }

    let safe_name = Path::new(&update.file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("etap-mys-update.bin");
    let target_path = std::env::temp_dir().join(format!("etap-mys-update-{safe_name}"));
    tokio::fs::write(&target_path, &bytes)
        .await
        .map_err(|e| format!("İndirilen paket diske yazılamadı: {e}"))?;

    info!(path = %target_path.display(), "Güncelleme paketi doğrulandı ve kaydedildi");
    Ok(target_path)
}

/// İndirilen ve doğrulanan güncellemeyi platforma göre uygular.
/// Başarılı olduğunda mevcut süreç yeniden başlatılmak üzere sonlandırılabilir (`Ok(true)`).
pub async fn apply_downloaded_update(package_path: &Path) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        apply_windows_zip_update(package_path)?;
        return Ok(true);
    }

    #[cfg(target_os = "linux")]
    {
        apply_linux_deb_update(package_path).await?;
        return Ok(false);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = package_path;
        tracing::warn!("Bu platformda otomatik güncelleme uygulaması desteklenmiyor.");
        Err("Bu platformda otomatik kurulum desteklenmiyor".to_string())
    }
}

#[cfg(target_os = "windows")]
fn apply_windows_zip_update(zip_path: &Path) -> Result<(), String> {
    let current_exe =
        std::env::current_exe().map_err(|e| format!("Mevcut exe yolu alınamadı: {e}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "Kurulum dizini bulunamadı".to_string())?;
    let extract_dir = std::env::temp_dir().join(format!(
        "etap-mys-extract-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let script_path = std::env::temp_dir().join("etap-mys-apply-update.cmd");

    let args: Vec<String> = std::env::args().skip(1).collect();
    let quoted_args = args
        .iter()
        .map(|a| format!("\"{}\"", a.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" ");

    // Çalışan exe'nin kapanmasını bekler, zip'i açar, exe'leri yeniler ve ajanı tekrar başlatır.
    let script = format!(
        "@echo off\r\n\
         timeout /t 2 /nobreak >nul\r\n\
         powershell -NoProfile -ExecutionPolicy Bypass -Command \"Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force\"\r\n\
         if exist \"{}\\etap-mys-agent.exe\" copy /Y \"{}\\etap-mys-agent.exe\" \"{}\\etap-mys-agent.exe\" >nul\r\n\
         if exist \"{}\\etap-mys-popup.exe\" copy /Y \"{}\\etap-mys-popup.exe\" \"{}\\etap-mys-popup.exe\" >nul\r\n\
         start \"\" \"{}\" {}\r\n\
         rmdir /S /Q \"{}\" >nul 2>&1\r\n\
         del /F /Q \"{}\" >nul 2>&1\r\n",
        zip_path.display(),
        extract_dir.display(),
        extract_dir.display(),
        extract_dir.display(),
        install_dir.display(),
        extract_dir.display(),
        extract_dir.display(),
        install_dir.display(),
        current_exe.display(),
        quoted_args,
        extract_dir.display(),
        zip_path.display(),
    );

    std::fs::write(&script_path, script)
        .map_err(|e| format!("Güncelleme betiği yazılamadı: {e}"))?;

    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    std::process::Command::new("cmd")
        .args(["/C", &script_path.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("Güncelleme betiği başlatılamadı: {e}"))?;

    info!("Windows güncelleme betiği başlatıldı, ajan yeniden başlatılıyor...");
    Ok(())
}

#[cfg(target_os = "linux")]
async fn apply_linux_deb_update(deb_path: &Path) -> Result<(), String> {
    let ext = deb_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if ext != "deb" {
        return Err("Linux güncelleme paketi .deb formatında olmalıdır".to_string());
    }

    let deb_str = deb_path.to_string_lossy().to_string();
    info!(path = %deb_str, "Pardus/Debian .deb paketi kuruluyor");

    // Güncelleme sırasında postinst `systemctl restart etap-mys-agent.service` çağırdığında
    // apt-get/dpkg sürecinin ajan cgroup'u ile birlikte öldürülmemesi için ayrı bir systemd
    // geçici servisinde (transient unit) çalıştır.
    let unit_name = format!("etap-mys-ota-{}", uuid::Uuid::new_v4().simple());
    let shell_script = "dpkg --configure -a >/dev/null 2>&1 || true; DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends --allow-downgrades -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold \"$1\"";

    if let Ok(output) = tokio::process::Command::new("systemd-run")
        .args([
            "--no-block",
            "--collect",
            &format!("--unit={unit_name}"),
            "/bin/sh",
            "-c",
            shell_script,
            "etap-mys-ota",
            &deb_str,
        ])
        .output()
        .await
    {
        if output.status.success() {
            info!(unit = %unit_name, "OTA kurulum görevi ayrı systemd biriminde başlatıldı");
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        tracing::warn!(stderr = %stderr, "systemd-run başarısız, doğrudan apt-get deneniyor");
    }

    let _ = tokio::process::Command::new("dpkg")
        .args(["--configure", "-a"])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .await;

    let output = tokio::process::Command::new("apt-get")
        .args([
            "install",
            "-y",
            "--no-install-recommends",
            "--allow-downgrades",
            "-o",
            "Dpkg::Options::=--force-confdef",
            "-o",
            "Dpkg::Options::=--force-confold",
            &deb_str,
        ])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .output()
        .await
        .map_err(|e| format!("apt-get çalıştırılamadı: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        tracing::warn!(stderr = %stderr, "apt-get güncelleme başarısız oldu");
        return Err(format!("Paket kurulumu başarısız: {}", stderr.trim()));
    }
    Ok(())
}

/// Ajan çıkış işlemi için girilen yönetici parolasını merkezi sunucuda doğrular.
pub async fn verify_admin_password(
    server_ws_url: &str,
    token: &str,
    password: &str,
) -> Result<bool, String> {
    let base = ws_url_to_http_base(server_ws_url)
        .ok_or_else(|| "Sunucu HTTP adresi çözülemedi".to_string())?;
    let url = format!("{base}/api/agent/verify-admin-password");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))?;

    let resp = client
        .post(&url)
        .bearer_auth(token)
        .json(&serde_json::json!({ "password": password }))
        .send()
        .await
        .map_err(|e| format!("Sunucuya ulaşılamadı: {e}"))?;

    if resp.status().is_success() {
        Ok(true)
    } else if resp.status() == reqwest::StatusCode::FORBIDDEN {
        Err("Ajan belirteci (AGENT_TOKEN) sunucuyla eşleşmiyor.".to_string())
    } else if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        let body = resp.text().await.unwrap_or_default();
        if body.contains("belirteci") || body.contains("AGENT_TOKEN") {
            Err("Ajan belirteci (AGENT_TOKEN) sunucuyla eşleşmiyor.".to_string())
        } else {
            Ok(false)
        }
    } else {
        Err(format!("Sunucu doğrulama hatası (HTTP {})", resp.status()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ws_url_to_http_base() {
        assert_eq!(
            ws_url_to_http_base("ws://192.168.1.133:8080/ws/agent").as_deref(),
            Some("http://192.168.1.133:8080")
        );
        assert_eq!(
            ws_url_to_http_base("wss://mys.okul.local/ws/agent").as_deref(),
            Some("https://mys.okul.local")
        );
        assert_eq!(ws_url_to_http_base("invalid"), None);
    }

    #[test]
    fn test_sha256_hex() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"etap-mys"),
            "6fce75ad16207b258997f5fdc005acc9fb87a0a8143ed4cc41cd8d4c6c18c07c"
        );
    }
}
