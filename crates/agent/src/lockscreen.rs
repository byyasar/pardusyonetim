//! Kilit ekranı duyuru görseli önbellekleme, tarih aralığı seçimi ve platform uygulaması.

use crate::session::SessionInfo;
use crate::updater::ws_url_to_http_base;
use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use protocol::{BoardSignageConfig, LockscreenPoster};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// RFC3339 veya HTML `datetime-local` (`YYYY-MM-DDTHH:MM[:SS]`) tarih dizesini UTC zamana çevirir.
pub fn parse_schedule_datetime(raw: &str, tz_offset_secs: i32) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    let naive = NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M"))
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M"))
        .ok()?;
    let offset = FixedOffset::east_opt(tz_offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    offset
        .from_local_datetime(&naive)
        .single()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Verilen `now_utc` anının `[starts_at, ends_at]` tarih aralığında olup olmadığını kontrol eder.
pub fn is_within_optional_range(
    starts_at: Option<&str>,
    ends_at: Option<&str>,
    now_utc: DateTime<Utc>,
    tz_offset_secs: i32,
) -> bool {
    if let Some(s) = starts_at {
        if let Some(start_dt) = parse_schedule_datetime(s, tz_offset_secs) {
            if now_utc < start_dt {
                return false;
            }
        }
    }
    if let Some(e) = ends_at {
        if let Some(end_dt) = parse_schedule_datetime(e, tz_offset_secs) {
            if now_utc > end_dt {
                return false;
            }
        }
    }
    true
}

/// Aktif tarih aralığındaki en yüksek öncelikli kilit ekranı görselini seçer.
pub fn select_active_poster(
    posters: &[LockscreenPoster],
    now_utc: DateTime<Utc>,
    tz_offset_secs: i32,
) -> Option<&LockscreenPoster> {
    posters
        .iter()
        .filter(|p| {
            p.enabled
                && is_within_optional_range(
                    p.starts_at.as_deref(),
                    p.ends_at.as_deref(),
                    now_utc,
                    tz_offset_secs,
                )
        })
        .max_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.created_at.cmp(&b.created_at))
        })
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn lockscreen_cache_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let sys = PathBuf::from("/var/cache/etap-mys/lockscreen");
        if std::fs::create_dir_all(&sys).is_ok() {
            return sys;
        }
        let fallback = std::env::temp_dir().join("etap-mys-lockscreen");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(pd) = std::env::var("PROGRAMDATA") {
            let dir = PathBuf::from(pd).join("ETAP-MYS").join("lockscreen");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            let dir = PathBuf::from(la).join("ETAP-MYS").join("lockscreen");
            let _ = std::fs::create_dir_all(&dir);
            return dir;
        }
        let fallback = std::env::temp_dir().join("etap-mys-lockscreen");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let fallback = std::env::temp_dir().join("etap-mys-lockscreen");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
}

/// Kilit ekranı duyuru görselinin durumunu izleyen ve platforma uygulayan yönetici.
pub struct LockscreenManager {
    applied_poster_id: Option<String>,
    applied_sha256: Option<String>,
    last_error: Option<String>,
    cache_dir: PathBuf,
}

impl LockscreenManager {
    pub fn new() -> Self {
        Self {
            applied_poster_id: None,
            applied_sha256: None,
            last_error: None,
            cache_dir: lockscreen_cache_dir(),
        }
    }

    pub fn active_poster_id(&self) -> Option<String> {
        self.applied_poster_id.clone()
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }

    /// Güncel yapılandırma ve saate göre kilit ekranı görselini uygular veya orijinale döndürür.
    /// Durum değiştiyse `true` döner.
    pub async fn reconcile(
        &mut self,
        config: &BoardSignageConfig,
        server_ws_url: &str,
        token: &str,
        now_utc: DateTime<Utc>,
        session: &SessionInfo,
    ) -> bool {
        let desired = if config.settings.lockscreen_enabled {
            select_active_poster(
                &config.lockscreen_posters,
                now_utc,
                config.server_tz_offset_secs,
            )
        } else {
            None
        };

        match desired {
            Some(poster) => {
                if self.applied_poster_id.as_deref() == Some(poster.id.as_str())
                    && self.applied_sha256.as_deref() == Some(poster.sha256.as_str())
                    && self.last_error.is_none()
                {
                    return false;
                }

                match self
                    .ensure_downloaded(poster, server_ws_url, token)
                    .await
                {
                    Ok(local_path) => {
                        let res = apply_platform_lockscreen(&local_path, session);
                        match res {
                            Ok(()) => {
                                info!(
                                    poster_id = %poster.id,
                                    title = %poster.title,
                                    path = %local_path.display(),
                                    "Kilit ekranı duyuru görseli uygulandı"
                                );
                                self.applied_poster_id = Some(poster.id.clone());
                                self.applied_sha256 = Some(poster.sha256.clone());
                                self.last_error = None;
                            }
                            Err(err) => {
                                warn!(poster_id = %poster.id, "Kilit ekranı uygulanamadı: {err}");
                                self.applied_poster_id = None;
                                self.applied_sha256 = None;
                                self.last_error = Some(err);
                            }
                        }
                        true
                    }
                    Err(err) => {
                        warn!(poster_id = %poster.id, "Kilit ekranı görseli indirilemedi: {err}");
                        self.last_error = Some(err);
                        true
                    }
                }
            }
            None => {
                if self.applied_poster_id.is_none() && self.last_error.is_none() {
                    return false;
                }
                match restore_platform_lockscreen(session) {
                    Ok(()) => {
                        info!("Aktif kilit ekranı görseli kalmadı, varsayılan kilit ekranına dönüldü");
                        self.applied_poster_id = None;
                        self.applied_sha256 = None;
                        self.last_error = None;
                    }
                    Err(err) => {
                        warn!("Kilit ekranı geri yüklenemedi: {err}");
                        self.applied_poster_id = None;
                        self.applied_sha256 = None;
                        self.last_error = Some(err);
                    }
                }
                true
            }
        }
    }

    async fn ensure_downloaded(
        &self,
        poster: &LockscreenPoster,
        server_ws_url: &str,
        token: &str,
    ) -> Result<PathBuf, String> {
        let ext = Path::new(&poster.file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg")
            .to_ascii_lowercase();
        let target = self
            .cache_dir
            .join(format!("poster_{}.{}", poster.id, ext));

        if let Ok(existing) = tokio::fs::read(&target).await {
            if sha256_hex(&existing).eq_ignore_ascii_case(&poster.sha256) {
                return Ok(target);
            }
        }

        let base = ws_url_to_http_base(server_ws_url)
            .ok_or_else(|| "Geçersiz sunucu adresi".to_string())?;
        let url = format!("{base}{}", poster.download_path);
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| format!("HTTP istemci hatası: {e}"))?;
        let resp = client
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| format!("Görsel indirilemedi: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Sunucu hata kodu döndü: {}", resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Görsel içeriği okunamadı: {e}"))?;
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(&poster.sha256) {
            return Err("Kilit ekranı görseli SHA-256 doğrulamasından geçemedi.".to_string());
        }

        tokio::fs::create_dir_all(&self.cache_dir)
            .await
            .map_err(|e| format!("Önbellek dizini oluşturulamadı: {e}"))?;
        tokio::fs::write(&target, &bytes)
            .await
            .map_err(|e| format!("Görsel diske yazılamadı: {e}"))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Some(parent) = self.cache_dir.parent() {
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o755));
            }
            let _ = std::fs::set_permissions(&self.cache_dir, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644));
        }

        Ok(target)
    }
}

impl Default for LockscreenManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "linux")]
fn run_user_cmd_output(
    program: &str,
    args: &[&str],
    session: &SessionInfo,
) -> Option<std::process::Output> {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    let (uid, gid) = (session.uid?, session.gid?);
    let runtime_dir = session
        .xdg_runtime_dir
        .clone()
        .unwrap_or_else(|| format!("/run/user/{uid}"));
    let bus = format!("unix:path={runtime_dir}/bus");

    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus)
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env("DISPLAY", session.display.as_deref().unwrap_or(":0"))
        .uid(uid)
        .gid(gid);
    if let Some(ref home) = session.home_dir {
        cmd.env("HOME", home);
    }
    if let Some(ref user) = session.active_user {
        cmd.env("USER", user);
    }
    if let Some(ref xa) = session.xauthority {
        cmd.env("XAUTHORITY", xa);
    }
    cmd.output().ok()
}

#[cfg(target_os = "linux")]
fn backup_original_gsettings_once(cache_dir: &Path, session: &SessionInfo) {
    let backup_path = cache_dir.join("original_gsettings.json");
    if backup_path.exists() {
        return;
    }
    let mut map = serde_json::Map::new();
    for (schema, key) in [
        ("org.gnome.desktop.background", "picture-uri"),
        ("org.gnome.desktop.background", "picture-uri-dark"),
        ("org.gnome.desktop.screensaver", "picture-uri"),
        ("org.gnome.desktop.screensaver", "picture-uri-dark"),
    ] {
        if let Some(out) = run_user_cmd_output("gsettings", &["get", schema, key], session) {
            if out.status.success() {
                let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !val.is_empty() {
                    map.insert(format!("{schema}::{key}"), serde_json::Value::String(val));
                }
            }
        }
    }
    if !map.is_empty() {
        let _ = std::fs::write(backup_path, serde_json::Value::Object(map).to_string());
    }
}

#[cfg(target_os = "linux")]
fn apply_platform_lockscreen(image_path: &Path, session: &SessionInfo) -> Result<(), String> {
    use std::process::Command;

    let path_str = image_path.to_string_lossy();
    let file_uri = format!("file://{path_str}");
    let mut applied_any = false;

    if let Some(cache_dir) = image_path.parent() {
        backup_original_gsettings_once(cache_dir, session);
    }

    // 1. Sistem geneli dconf profili ve kuralı (GNOME 43+ / Pardus ETAP 23.5 kilit + arka plan)
    let dconf_profile_dir = Path::new("/etc/dconf/profile");
    let dconf_profile_user = dconf_profile_dir.join("user");
    if !dconf_profile_user.exists() && std::fs::create_dir_all(dconf_profile_dir).is_ok() {
        let _ = std::fs::write(&dconf_profile_user, "user-db:user\nsystem-db:local\n");
    }
    let dconf_dir = Path::new("/etc/dconf/db/local.d");
    if dconf_dir.exists() || std::fs::create_dir_all(dconf_dir).is_ok() {
        let conf_path = dconf_dir.join("99-etap-mys-lockscreen");
        let content = format!(
            "[org/gnome/desktop/screensaver]\npicture-uri='{file_uri}'\npicture-uri-dark='{file_uri}'\npicture-options='zoom'\n\n[org/gnome/desktop/background]\npicture-uri='{file_uri}'\npicture-uri-dark='{file_uri}'\npicture-options='zoom'\n"
        );
        if std::fs::write(&conf_path, content).is_ok() {
            let _ = Command::new("dconf").arg("update").status();
            applied_any = true;
        }
    }

    // 2. LightDM GTK Greeter (Pardus XFCE / light-locker kurulumları)
    let lightdm_dir = Path::new("/etc/lightdm/lightdm-gtk-greeter.conf.d");
    if Path::new("/etc/lightdm").exists() && std::fs::create_dir_all(lightdm_dir).is_ok() {
        let conf = lightdm_dir.join("99-etap-mys.conf");
        let content = format!("[greeter]\nbackground={path_str}\n");
        if std::fs::write(&conf, content).is_ok() {
            applied_any = true;
        }
    }

    // 3. Aktif kullanıcı oturumunda anlık gsettings (GNOME 43+ background+screensaver / Cinnamon)
    for (schema, key, val) in [
        ("org.gnome.desktop.background", "picture-uri", file_uri.as_str()),
        ("org.gnome.desktop.background", "picture-uri-dark", file_uri.as_str()),
        ("org.gnome.desktop.background", "picture-options", "zoom"),
        ("org.gnome.desktop.screensaver", "picture-uri", file_uri.as_str()),
        ("org.gnome.desktop.screensaver", "picture-uri-dark", file_uri.as_str()),
        ("org.gnome.desktop.screensaver", "picture-options", "zoom"),
        ("org.cinnamon.desktop.screensaver", "picture-uri", file_uri.as_str()),
    ] {
        if let Some(out) = run_user_cmd_output("gsettings", &["set", schema, key, val], session) {
            if out.status.success() {
                applied_any = true;
            }
        }
    }

    // 4. XFCE screensaver varsa (Pardus XFCE)
    if let Some(out) = run_user_cmd_output(
        "xfconf-query",
        &[
            "-c",
            "xfce4-screensaver",
            "-p",
            "/lock/background-image",
            "--create",
            "-t",
            "string",
            "-s",
            &path_str,
        ],
        session,
    ) {
        if out.status.success() {
            applied_any = true;
        }
    }

    if applied_any {
        Ok(())
    } else {
        Err("Pardus/Linux kilit ekranı arka ucu (dconf/gsettings/lightdm/xfconf) uygulanamadı.".to_string())
    }
}

#[cfg(target_os = "linux")]
fn restore_platform_lockscreen(session: &SessionInfo) -> Result<(), String> {
    use std::process::Command;

    let dconf_file = Path::new("/etc/dconf/db/local.d/99-etap-mys-lockscreen");
    if dconf_file.exists() {
        let _ = std::fs::remove_file(dconf_file);
        let _ = Command::new("dconf").arg("update").status();
    }

    let lightdm_file = Path::new("/etc/lightdm/lightdm-gtk-greeter.conf.d/99-etap-mys.conf");
    if lightdm_file.exists() {
        let _ = std::fs::remove_file(lightdm_file);
    }

    let backup_path = lockscreen_cache_dir().join("original_gsettings.json");
    if let Ok(raw) = std::fs::read_to_string(&backup_path) {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&raw) {
            for (k, v) in map {
                if let (Some((schema, key)), Some(val)) = (k.split_once("::"), v.as_str()) {
                    let clean_val = val.trim_matches('\'');
                    let _ = run_user_cmd_output("gsettings", &["set", schema, key, clean_val], session);
                }
            }
        }
        let _ = std::fs::remove_file(&backup_path);
    } else {
        for (schema, key) in [
            ("org.gnome.desktop.background", "picture-uri"),
            ("org.gnome.desktop.background", "picture-uri-dark"),
            ("org.gnome.desktop.screensaver", "picture-uri"),
            ("org.gnome.desktop.screensaver", "picture-uri-dark"),
        ] {
            let _ = run_user_cmd_output("gsettings", &["reset", schema, key], session);
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn run_reg_hidden(args: &[&str]) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let out = Command::new("reg.exe")
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("reg.exe çalıştırılamadı: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(stderr.trim().to_string())
    }
}

#[cfg(target_os = "windows")]
fn set_windows_wallpaper(path: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SPI_SETDESKWALLPAPER,
    };
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_mut_ptr() as *mut core::ffi::c_void,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

#[cfg(target_os = "windows")]
fn get_windows_wallpaper() -> Option<String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETDESKWALLPAPER,
    };
    let mut buf = vec![0u16; 1024];
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            buf.as_mut_ptr() as *mut core::ffi::c_void,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]).trim().to_string();
    if path.is_empty() {
        None
    } else {
        Some(path)
    }
}

#[cfg(target_os = "windows")]
fn apply_platform_lockscreen(image_path: &Path, _session: &SessionInfo) -> Result<(), String> {
    let path_str = image_path.to_string_lossy().to_string();
    let mut applied_any = false;

    // 1. Orijinal masaüstü duvar kağıdını ilk kez yedekle ve yeni görseli masaüstüne uygula
    if let Some(cache_dir) = image_path.parent() {
        let backup = cache_dir.join("original_wallpaper.txt");
        if !backup.exists() {
            if let Some(orig) = get_windows_wallpaper() {
                let _ = std::fs::write(&backup, orig);
            }
        }
    }
    if set_windows_wallpaper(&path_str) {
        applied_any = true;
    }

    // 2. Kilit ekranı politikası (yönetici hakları varsa uygulanır)
    let csp_key = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP";
    let pol_key = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization";

    let r1 = run_reg_hidden(&["add", csp_key, "/v", "LockScreenImagePath", "/t", "REG_SZ", "/d", &path_str, "/f"]);
    let r2 = run_reg_hidden(&["add", csp_key, "/v", "LockScreenImageUrl", "/t", "REG_SZ", "/d", &path_str, "/f"]);
    let r3 = run_reg_hidden(&["add", csp_key, "/v", "LockScreenImageStatus", "/t", "REG_DWORD", "/d", "1", "/f"]);
    let r4 = run_reg_hidden(&["add", pol_key, "/v", "LockScreenImage", "/t", "REG_SZ", "/d", &path_str, "/f"]);

    if (r1.is_ok() && r2.is_ok() && r3.is_ok()) || r4.is_ok() {
        applied_any = true;
    }

    if applied_any {
        Ok(())
    } else {
        Err("Windows masaüstü ve kilit ekranı görseli uygulanamadı.".to_string())
    }
}

#[cfg(target_os = "windows")]
fn restore_platform_lockscreen(_session: &SessionInfo) -> Result<(), String> {
    // 1. Masaüstü duvar kağıdını yedeklenen orijinal görsele döndür
    let backup = lockscreen_cache_dir().join("original_wallpaper.txt");
    if let Ok(orig) = std::fs::read_to_string(&backup) {
        let orig = orig.trim();
        if !orig.is_empty() {
            let _ = set_windows_wallpaper(orig);
        }
        let _ = std::fs::remove_file(&backup);
    }

    // 2. Kilit ekranı kayıt defteri anahtarlarını temizle
    let csp_key = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PersonalizationCSP";
    let pol_key = r"HKLM\SOFTWARE\Policies\Microsoft\Windows\Personalization";
    for val in ["LockScreenImagePath", "LockScreenImageUrl", "LockScreenImageStatus"] {
        let _ = run_reg_hidden(&["delete", csp_key, "/v", val, "/f"]);
    }
    let _ = run_reg_hidden(&["delete", pol_key, "/v", "LockScreenImage", "/f"]);
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn apply_platform_lockscreen(_image_path: &Path, _session: &SessionInfo) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn restore_platform_lockscreen(_session: &SessionInfo) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::TargetType;

    fn sample_poster(id: &str, priority: i32, starts: Option<&str>, ends: Option<&str>) -> LockscreenPoster {
        LockscreenPoster {
            id: id.to_string(),
            title: id.to_string(),
            file_name: format!("{id}.jpg"),
            mime_type: "image/jpeg".to_string(),
            sha256: "abc".to_string(),
            download_path: format!("/api/agent/signage/lockscreen/{id}"),
            starts_at: starts.map(str::to_string),
            ends_at: ends.map(str::to_string),
            priority,
            target_type: TargetType::All,
            target_id: None,
            enabled: true,
            created_by: "admin".to_string(),
            created_at: "2026-12-30T08:00:00Z".to_string(),
        }
    }

    #[test]
    fn test_select_active_poster_respects_date_range_and_priority() {
        let now = DateTime::parse_from_rfc3339("2026-12-30T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let posters = vec![
            sample_poster("expired", 10, Some("2026-12-01T00:00"), Some("2026-12-29T23:59")),
            sample_poster("future", 20, Some("2026-12-31T00:00"), None),
            sample_poster("low", 1, Some("2026-12-30T08:00"), Some("2026-12-30T18:00")),
            sample_poster("high", 5, Some("2026-12-30T08:00"), Some("2026-12-30T18:00")),
        ];
        let picked = select_active_poster(&posters, now, 0).expect("aktif görsel seçilmeli");
        assert_eq!(picked.id, "high");
    }
}
