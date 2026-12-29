//! Aktif kullanıcı oturumu ve ekran kilidi tespiti.

use crate::config::AgentConfig;

/// Tahtadaki aktif kullanıcı oturumu ve grafik ortam bilgileri.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionInfo {
    pub active_user: Option<String>,
    pub teacher_name: Option<String>,
    pub is_locked: bool,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub home_dir: Option<String>,
    pub display: Option<String>,
    pub xauthority: Option<String>,
    pub xdg_runtime_dir: Option<String>,
}

/// `loginctl list-sessions --no-legend` çıktısındaki tek bir oturum satırı.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginctlSessionEntry {
    pub session_id: String,
    pub uid: Option<u32>,
    pub user: String,
}

/// `loginctl show-session <id>` çıktısından ayrıştırılan oturum detayları.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoginctlSessionDetails {
    pub id: String,
    pub name: Option<String>,
    pub uid: Option<u32>,
    pub session_type: Option<String>,
    pub state: Option<String>,
    pub active: bool,
    pub locked_hint: bool,
    pub display: Option<String>,
    pub class: Option<String>,
}

/// `/etc/passwd` içeriğinden belirtilen kullanıcının GECOS tam adını ayrıştırır.
/// GECOS ilk alanı boşsa kullanıcı adına geri döner; kullanıcı bulunamazsa `None` döner.
pub fn parse_passwd_gecos(passwd_content: &str, username: &str) -> Option<String> {
    for line in passwd_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.split(':');
        let Some(name) = fields.next() else {
            continue;
        };
        if name != username {
            continue;
        }
        // passwd formatı: name:passwd:uid:gid:gecos:home:shell
        let gecos = fields.nth(3).unwrap_or("");
        let full_name = gecos.split(',').next().unwrap_or("").trim();
        if full_name.is_empty() {
            return Some(username.to_string());
        }
        return Some(full_name.to_string());
    }
    None
}

/// `/etc/passwd` içeriğinden kullanıcının `(uid, gid, home_dir)` bilgisini çözer.
pub fn parse_passwd_ids(passwd_content: &str, username: &str) -> Option<(u32, u32, String)> {
    for line in passwd_content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = trimmed.split(':').collect();
        if fields.len() >= 6 && fields[0] == username {
            let uid = fields[2].parse::<u32>().ok()?;
            let gid = fields[3].parse::<u32>().ok()?;
            let home = fields[5].to_string();
            return Some((uid, gid, home));
        }
    }
    None
}

/// `loginctl list-sessions --no-legend` çıktısını oturum listesine dönüştürür.
pub fn parse_loginctl_sessions(list_output: &str) -> Vec<LoginctlSessionEntry> {
    let mut entries = Vec::new();
    for line in list_output.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let session_id = parts[0].to_string();
        let uid = parts[1].parse::<u32>().ok();
        let user = parts[2].to_string();
        entries.push(LoginctlSessionEntry {
            session_id,
            uid,
            user,
        });
    }
    entries
}

/// `loginctl show-session <id>` anahtar=değer çıktısını ayrıştırır.
pub fn parse_loginctl_show_session(show_output: &str) -> LoginctlSessionDetails {
    let mut details = LoginctlSessionDetails::default();
    for line in show_output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key {
            "Id" => details.id = value.to_string(),
            "Name" => details.name = Some(value.to_string()),
            "User" => details.uid = value.parse::<u32>().ok(),
            "Type" => details.session_type = Some(value.to_ascii_lowercase()),
            "State" => details.state = Some(value.to_ascii_lowercase()),
            "Active" => details.active = value.eq_ignore_ascii_case("yes"),
            "LockedHint" => details.locked_hint = value.eq_ignore_ascii_case("yes"),
            "Display" => details.display = Some(value.to_string()),
            "Class" => details.class = Some(value.to_ascii_lowercase()),
            _ => {}
        }
    }
    details
}

/// Oturum detayları arasından aktif grafik (X11/Wayland) kullanıcı oturumunu seçer.
pub fn select_active_graphical_session(
    details: &[LoginctlSessionDetails],
) -> Option<&LoginctlSessionDetails> {
    details.iter().find(|s| {
        let is_graphical = matches!(s.session_type.as_deref(), Some("x11" | "wayland"));
        let is_active = s.active || matches!(s.state.as_deref(), Some("active"));
        let is_user_class = !matches!(s.class.as_deref(), Some("greeter"));
        is_graphical && is_active && is_user_class
    })
}

/// Çalışma zamanında aktif kullanıcı oturumunu ve ekran kilidi durumunu tespit eder.
pub fn detect_session(config: &AgentConfig) -> SessionInfo {
    if config.simulate_no_session {
        return SessionInfo::default();
    }

    let mut info = detect_platform_session();

    if let Some(ref override_name) = config.teacher_name_override {
        if info.active_user.is_some() {
            info.teacher_name = Some(override_name.clone());
        }
    }

    if config.simulate_locked {
        info.is_locked = true;
    }

    info
}

#[cfg(target_os = "linux")]
fn detect_platform_session() -> SessionInfo {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    let Ok(list_out) = Command::new("loginctl")
        .args(["list-sessions", "--no-legend"])
        .output()
    else {
        return SessionInfo::default();
    };
    if !list_out.status.success() {
        return SessionInfo::default();
    }

    let entries = parse_loginctl_sessions(&String::from_utf8_lossy(&list_out.stdout));
    let mut details = Vec::new();
    for entry in &entries {
        if let Ok(show_out) = Command::new("loginctl")
            .args(["show-session", &entry.session_id])
            .output()
        {
            if show_out.status.success() {
                details.push(parse_loginctl_show_session(&String::from_utf8_lossy(
                    &show_out.stdout,
                )));
            }
        }
    }

    let Some(active) = select_active_graphical_session(&details) else {
        return SessionInfo::default();
    };

    let Some(username) = active.name.clone() else {
        return SessionInfo::default();
    };

    let passwd_content = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let teacher_name =
        parse_passwd_gecos(&passwd_content, &username).or_else(|| Some(username.clone()));
    let passwd_ids = parse_passwd_ids(&passwd_content, &username);

    let uid = active.uid.or_else(|| passwd_ids.as_ref().map(|(u, _, _)| *u));
    let gid = passwd_ids.as_ref().map(|(_, g, _)| *g);
    let home = passwd_ids.as_ref().map(|(_, _, h)| h.as_str());

    let xdg_runtime_dir = uid.map(|u| format!("/run/user/{u}"));
    let xauthority = home
        .map(|h| format!("{h}/.Xauthority"))
        .filter(|p| Path::new(p).exists())
        .or_else(|| {
            xdg_runtime_dir
                .as_deref()
                .map(|dir| format!("{dir}/gdm/Xauthority"))
                .filter(|p| Path::new(p).exists())
        });

    let display = active.display.clone().or_else(|| Some(":0".to_string()));

    SessionInfo {
        active_user: Some(username),
        teacher_name,
        is_locked: active.locked_hint,
        uid,
        gid,
        home_dir: home.map(str::to_string),
        display,
        xauthority,
        xdg_runtime_dir,
    }
}

#[cfg(not(target_os = "linux"))]
fn detect_platform_session() -> SessionInfo {
    let active_user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    let home_dir = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());

    SessionInfo {
        teacher_name: active_user.clone(),
        active_user,
        is_locked: false,
        home_dir,
        ..Default::default()
    }
}
