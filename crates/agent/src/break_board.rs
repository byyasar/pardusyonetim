//! Teneffüs Panosu motoru: yerel medya önbelleği, Range destekli mini HTTP sunucusu,
//! zil/teneffüs zamanlayıcısı ve izole kiosk tarayıcı yönetimi.

use crate::lockscreen::is_within_optional_range;
use crate::session::SessionInfo;
use crate::updater::ws_url_to_http_base;
use chrono::{DateTime, Datelike, FixedOffset, NaiveTime, TimeZone, Timelike, Utc, Weekday};
use protocol::{
    parse_hhmm_to_minutes, BoardSignageConfig, BreakMediaType, SIGNAGE_PLAYER_HTML,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, Mutex, RwLock};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};

/// O an aktif olan teneffüs penceresi.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveBreakWindow {
    pub slot_key: String,
    pub label: String,
    pub ends_at_ms: i64,
}

fn weekday_bit(w: Weekday) -> u8 {
    match w {
        Weekday::Mon => 1,
        Weekday::Tue => 2,
        Weekday::Wed => 4,
        Weekday::Thu => 8,
        Weekday::Fri => 16,
        Weekday::Sat => 32,
        Weekday::Sun => 64,
    }
}

/// Güncel zamana göre aktif manuel veya planlı teneffüs penceresini bulur.
pub fn find_active_break_window(
    config: &BoardSignageConfig,
    now_utc: DateTime<Utc>,
) -> Option<ActiveBreakWindow> {
    if !config.settings.break_board_enabled {
        return None;
    }

    if let Some(ref ov) = config.manual_override {
        if ov.active {
            if let Ok(ends) = DateTime::parse_from_rfc3339(&ov.ends_at_utc) {
                let ends_utc = ends.with_timezone(&Utc);
                if now_utc < ends_utc {
                    return Some(ActiveBreakWindow {
                        slot_key: format!("manual:{}", ov.ends_at_utc),
                        label: ov.label.clone(),
                        ends_at_ms: ends_utc.timestamp_millis(),
                    });
                }
            }
        }
    }

    let offset = FixedOffset::east_opt(config.server_tz_offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
    let local_now = now_utc.with_timezone(&offset);
    let day_bit = weekday_bit(local_now.weekday());
    let now_mins = local_now.hour() * 60 + local_now.minute();
    let date_key = local_now.format("%Y-%m-%d");

    for slot in &config.break_schedules {
        if !slot.enabled || (slot.days_mask & day_bit) == 0 {
            continue;
        }
        let (Some(start_m), Some(end_m)) = (
            parse_hhmm_to_minutes(&slot.start_time),
            parse_hhmm_to_minutes(&slot.end_time),
        ) else {
            continue;
        };
        if now_mins >= start_m && now_mins < end_m {
            let end_h = end_m / 60;
            let end_min = end_m % 60;
            if let Some(naive_t) = NaiveTime::from_hms_opt(end_h, end_min, 0) {
                let naive_dt = local_now.date_naive().and_time(naive_t);
                if let Some(end_dt) = offset.from_local_datetime(&naive_dt).single() {
                    return Some(ActiveBreakWindow {
                        slot_key: format!("slot:{}:{}:{}", date_key, slot.id, slot.end_time),
                        label: slot.label.clone(),
                        ends_at_ms: end_dt.with_timezone(&Utc).timestamp_millis(),
                    });
                }
            }
        }
    }
    None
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

fn media_cache_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        let sys = PathBuf::from("/var/cache/etap-mys/media");
        if std::fs::create_dir_all(&sys).is_ok() {
            return sys;
        }
        let fallback = std::env::temp_dir().join("etap-mys-media");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(pd) = std::env::var("PROGRAMDATA") {
            let dir = PathBuf::from(pd).join("ETAP-MYS").join("media");
            if std::fs::create_dir_all(&dir).is_ok() {
                return dir;
            }
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            let dir = PathBuf::from(la).join("ETAP-MYS").join("media");
            let _ = std::fs::create_dir_all(&dir);
            return dir;
        }
        let fallback = std::env::temp_dir().join("etap-mys-media");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let fallback = std::env::temp_dir().join("etap-mys-media");
        let _ = std::fs::create_dir_all(&fallback);
        fallback
    }
}

fn local_media_filename(id: &str, file_name: &str) -> String {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("bin")
        .to_ascii_lowercase();
    format!("media_{id}.{ext}")
}

fn local_slide_filename(id: &str, index: u32) -> String {
    format!("slide_{id}_{index:03}.jpg")
}

struct SharedBreakState {
    config: Option<BoardSignageConfig>,
    server_ws_url: String,
    token: String,
    clock_offset_ms: i64,
    active_window: Option<ActiveBreakWindow>,
    dismissed_slot_key: Option<String>,
    cache_dir: PathBuf,
}

/// Teneffüs panosu yöneticisi (yerel HTTP sunucusu + önbellek + kiosk yaşam döngüsü).
pub struct BreakBoardManager {
    shared: Arc<RwLock<SharedBreakState>>,
    kiosk_child: Arc<Mutex<Option<Child>>>,
    launched_slot_key: Option<String>,
    local_port: u16,
    last_error: Option<String>,
}

impl BreakBoardManager {
    /// Yerel mini HTTP sunucusunu arka planda başlatarak yeni yönetici oluşturur.
    pub async fn start() -> Self {
        let cache_dir = media_cache_dir();
        let shared = Arc::new(RwLock::new(SharedBreakState {
            config: None,
            server_ws_url: String::new(),
            token: String::new(),
            clock_offset_ms: 0,
            active_window: None,
            dismissed_slot_key: None,
            cache_dir,
        }));
        let kiosk_child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let listener = TcpListener::bind("127.0.0.1:0").await;
        let local_port = match listener {
            Ok(l) => {
                let port = l.local_addr().map(|a| a.port()).unwrap_or(0);
                let shared_srv = Arc::clone(&shared);
                let child_srv = Arc::clone(&kiosk_child);
                tokio::spawn(async move {
                    run_local_http_server(l, shared_srv, child_srv).await;
                });
                info!(port, "Yerel teneffüs panosu HTTP sunucusu başlatıldı");
                port
            }
            Err(err) => {
                warn!("Yerel teneffüs panosu HTTP sunucusu başlatılamadı: {err}");
                0
            }
        };

        Self {
            shared,
            kiosk_child,
            launched_slot_key: None,
            local_port,
            last_error: None,
        }
    }

    pub fn is_active(&self) -> bool {
        if self.launched_slot_key.is_some() {
            return true;
        }
        if let Ok(mut guard) = self.kiosk_child.lock() {
            if let Some(ref mut child) = *guard {
                match child.try_wait() {
                    Ok(Some(_)) => {
                        *guard = None;
                        return false;
                    }
                    Ok(None) => return true,
                    Err(_) => return false,
                }
            }
        }
        false
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.clone()
    }

    /// Yeni sunucu yapılandırmasını uygular, saat ofsetini günceller ve medyaları arka planda indirir.
    pub fn update_config(
        &self,
        config: BoardSignageConfig,
        server_ws_url: String,
        token: String,
    ) {
        let clock_offset_ms = DateTime::parse_from_rfc3339(&config.server_time_utc)
            .map(|srv| srv.with_timezone(&Utc).timestamp_millis() - Utc::now().timestamp_millis())
            .unwrap_or(0);

        let cache_dir = {
            let mut guard = self.shared.write().unwrap();
            // Yeni manuel başlatma geldiyse önceki kapatma bilgisini sıfırla
            if let Some(ref ov) = config.manual_override {
                if ov.active {
                    let key = format!("manual:{}", ov.ends_at_utc);
                    if guard.dismissed_slot_key.as_deref() != Some(key.as_str()) {
                        guard.dismissed_slot_key = None;
                    }
                }
            }
            guard.clock_offset_ms = clock_offset_ms;
            guard.server_ws_url = server_ws_url.clone();
            guard.token = token.clone();
            guard.config = Some(config.clone());
            guard.cache_dir.clone()
        };

        tokio::spawn(async move {
            sync_media_cache(&config, &server_ws_url, &token, &cache_dir).await;
        });
    }

    /// Her saniye çağrılır: aktif teneffüs varsa kiosk'u açar, bittiyse veya ekran kilitlendiyse kapatır.
    /// Aktiflik durumu değiştiyse `true` döner.
    pub fn tick(&mut self, session: &SessionInfo) -> bool {
        let was_active = self.is_active();
        let (window, dismissed_key, can_show) = {
            let mut guard = self.shared.write().unwrap();
            let now_ms = Utc::now().timestamp_millis() + guard.clock_offset_ms;
            let now_utc = DateTime::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);
            let win = guard
                .config
                .as_ref()
                .and_then(|c| find_active_break_window(c, now_utc));
            guard.active_window = win.clone();
            let dismissed = guard.dismissed_slot_key.clone();
            let has_session = session.active_user.is_some() && !session.is_locked;
            (win, dismissed, has_session)
        };

        match window {
            Some(win) if can_show && self.local_port > 0 => {
                if dismissed_key.as_deref() == Some(win.slot_key.as_str()) {
                    if self.launched_slot_key.is_some() || was_active {
                        self.stop_kiosk();
                        self.launched_slot_key = None;
                    }
                } else if self.launched_slot_key.as_deref() != Some(win.slot_key.as_str()) {
                    let url = format!("http://127.0.0.1:{}/", self.local_port);
                    match spawn_kiosk_browser(&url, session) {
                        Ok(child) => {
                            info!(label = %win.label, "Teneffüs panosu tam ekran başlatıldı");
                            if let Ok(mut g) = self.kiosk_child.lock() {
                                *g = Some(child);
                            }
                            self.launched_slot_key = Some(win.slot_key.clone());
                            self.last_error = None;
                        }
                        Err(err) => {
                            warn!("Teneffüs panosu kiosk tarayıcı başlatılamadı: {err}");
                            self.last_error = Some(err);
                        }
                    }
                }
            }
            _ => {
                if self.launched_slot_key.is_some() || was_active {
                    info!("Teneffüs süresi sona erdi veya sunucudan durduruldu, pano kapatılıyor");
                    self.stop_kiosk();
                    self.launched_slot_key = None;
                }
            }
        }

        self.is_active() != was_active
    }

    /// Açık kiosk penceresini ve tüm alt süreç ağacını temizce sonlandırır.
    pub fn stop_kiosk(&self) {
        if let Ok(mut guard) = self.kiosk_child.lock() {
            if let Some(mut child) = guard.take() {
                kill_kiosk_child(&mut child);
            }
        }
        cleanup_platform_kiosk_processes();
    }
}

async fn sync_media_cache(
    config: &BoardSignageConfig,
    server_ws_url: &str,
    token: &str,
    cache_dir: &Path,
) {
    let Some(base) = ws_url_to_http_base(server_ws_url) else {
        return;
    };
    let _ = tokio::fs::create_dir_all(cache_dir).await;
    let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(120))
        .build()
    else {
        return;
    };

    let mut expected_files = HashSet::new();

    for item in &config.break_media {
        if !item.enabled {
            continue;
        }
        match item.media_type {
            BreakMediaType::Image | BreakMediaType::Video => {
                let fname = local_media_filename(&item.id, &item.file_name);
                expected_files.insert(fname.clone());
                let target = cache_dir.join(&fname);
                ensure_cached_file(
                    &client,
                    &format!("{base}{}", item.download_path),
                    token,
                    &target,
                    &item.sha256,
                )
                .await;
            }
            BreakMediaType::Presentation => {
                for slide in &item.slides {
                    let fname = local_slide_filename(&item.id, slide.index);
                    expected_files.insert(fname.clone());
                    let target = cache_dir.join(&fname);
                    ensure_cached_file(
                        &client,
                        &format!("{base}{}", slide.download_path),
                        token,
                        &target,
                        &slide.sha256,
                    )
                    .await;
                }
            }
        }
    }

    // Artık kullanılmayan eski önbellek dosyalarını temizle
    if let Ok(mut rd) = tokio::fs::read_dir(cache_dir).await {
        while let Ok(Some(ent)) = rd.next_entry().await {
            if let Some(name) = ent.file_name().to_str() {
                if !expected_files.contains(name) {
                    let _ = tokio::fs::remove_file(ent.path()).await;
                }
            }
        }
    }
}

async fn ensure_cached_file(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    target: &Path,
    expected_sha256: &str,
) {
    if let Ok(existing) = tokio::fs::read(target).await {
        if sha256_hex(&existing).eq_ignore_ascii_case(expected_sha256) {
            return;
        }
    }
    match client.get(url).bearer_auth(token).send().await {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(bytes) = resp.bytes().await {
                if sha256_hex(&bytes).eq_ignore_ascii_case(expected_sha256) {
                    if let Err(err) = tokio::fs::write(target, &bytes).await {
                        warn!(path = %target.display(), "Pano medyası diske yazılamadı: {err}");
                    }
                } else {
                    warn!(%url, "Pano medyası SHA-256 uyuşmadı");
                }
            }
        }
        Ok(resp) => {
            warn!(%url, status = %resp.status(), "Pano medyası indirilemedi");
        }
        Err(err) => {
            warn!(%url, "Pano medyası indirme hatası: {err}");
        }
    }
}

// ============================================================================
// Yerel Mini HTTP Sunucusu (127.0.0.1, Range / 206 destekli)
// ============================================================================

async fn run_local_http_server(
    listener: TcpListener,
    shared: Arc<RwLock<SharedBreakState>>,
    kiosk_child: Arc<Mutex<Option<Child>>>,
) {
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let s = Arc::clone(&shared);
        let c = Arc::clone(&kiosk_child);
        tokio::spawn(async move {
            let _ = handle_local_http_conn(stream, s, c).await;
        });
    }
}

async fn handle_local_http_conn(
    mut stream: TcpStream,
    shared: Arc<RwLock<SharedBreakState>>,
    kiosk_child: Arc<Mutex<Option<Child>>>,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; 16384];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let header_end = buf[..n]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4)
        .unwrap_or(n);
    let req_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = req_str.lines();
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let mut range_header: Option<String> = None;
    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("range") {
                range_header = Some(v.trim().to_string());
            } else if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0).min(8192);
            }
        }
    }

    let mut body_bytes = buf[header_end..n].to_vec();
    while body_bytes.len() < content_length {
        let mut chunk = vec![0u8; (content_length - body_bytes.len()).min(2048)];
        let read_n = stream.read(&mut chunk).await?;
        if read_n == 0 {
            break;
        }
        body_bytes.extend_from_slice(&chunk[..read_n]);
    }

    match (method, path) {
        ("GET", "/") => {
            write_http_response(
                &mut stream,
                "200 OK",
                "text/html; charset=utf-8",
                SIGNAGE_PLAYER_HTML.as_bytes(),
            )
            .await?;
        }
        ("GET", "/api/local/state") => {
            let payload = build_local_player_state_json(&shared);
            write_http_response(
                &mut stream,
                "200 OK",
                "application/json; charset=utf-8",
                payload.as_bytes(),
            )
            .await?;
        }
        ("POST", "/api/local/dismiss") => {
            #[derive(serde::Deserialize)]
            struct DismissReq {
                password: String,
            }
            let parsed = serde_json::from_slice::<DismissReq>(&body_bytes);
            let password = match parsed {
                Ok(r) if !r.password.is_empty() => r.password,
                _ => {
                    let err_json = json!({ "error": "Yönetici parolası gereklidir." }).to_string();
                    write_http_response(
                        &mut stream,
                        "400 Bad Request",
                        "application/json; charset=utf-8",
                        err_json.as_bytes(),
                    )
                    .await?;
                    return Ok(());
                }
            };

            let (srv_url, tok) = {
                let g = shared.read().unwrap();
                (g.server_ws_url.clone(), g.token.clone())
            };

            match crate::updater::verify_admin_password(&srv_url, &tok, &password).await {
                Ok(true) => {
                    {
                        let mut g = shared.write().unwrap();
                        if let Some(ref win) = g.active_window {
                            g.dismissed_slot_key = Some(win.slot_key.clone());
                        }
                    }
                    write_http_response(
                        &mut stream,
                        "200 OK",
                        "application/json; charset=utf-8",
                        br#"{"ok":true}"#,
                    )
                    .await?;
                    tokio::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                        if let Ok(mut g) = kiosk_child.lock() {
                            if let Some(mut child) = g.take() {
                                kill_kiosk_child(&mut child);
                            }
                        }
                        cleanup_platform_kiosk_processes();
                    });
                }
                Ok(false) => {
                    let err_json = json!({ "error": "Yönetici parolası hatalı." }).to_string();
                    write_http_response(
                        &mut stream,
                        "401 Unauthorized",
                        "application/json; charset=utf-8",
                        err_json.as_bytes(),
                    )
                    .await?;
                }
                Err(err) => {
                    let err_json = json!({
                        "error": format!("Sunucuda parola doğrulanamadı: {err}")
                    })
                    .to_string();
                    write_http_response(
                        &mut stream,
                        "503 Service Unavailable",
                        "application/json; charset=utf-8",
                        err_json.as_bytes(),
                    )
                    .await?;
                }
            }
        }
        ("GET", p) if p.starts_with("/media/") => {
            let file_name = &p["/media/".len()..];
            if file_name.is_empty()
                || file_name.contains("..")
                || file_name.contains('/')
                || file_name.contains('\\')
            {
                write_http_response(&mut stream, "400 Bad Request", "text/plain", b"Bad path")
                    .await?;
                return Ok(());
            }
            let cache_dir = shared.read().unwrap().cache_dir.clone();
            let file_path = cache_dir.join(file_name);
            serve_local_media_file(&mut stream, &file_path, range_header.as_deref()).await?;
        }
        _ => {
            write_http_response(&mut stream, "404 Not Found", "text/plain", b"Not Found").await?;
        }
    }
    Ok(())
}

fn build_local_player_state_json(shared: &Arc<RwLock<SharedBreakState>>) -> String {
    let guard = shared.read().unwrap();
    let now_ms = Utc::now().timestamp_millis() + guard.clock_offset_ms;
    let now_utc = DateTime::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);

    let Some(ref cfg) = guard.config else {
        return json!({
            "server_now_ms": now_ms,
            "ends_at_ms": 0,
            "break_label": "Teneffüs Saati",
            "school_name": "ETAP MYS",
            "theme": "dark",
            "ticker_speed": "normal",
            "video_muted": true,
            "show_clock": true,
            "show_countdown": true,
            "allow_teacher_dismiss": true,
            "tickers": [],
            "items": [],
        })
        .to_string();
    };

    let mut items = Vec::new();
    for m in &cfg.break_media {
        if !m.enabled
            || !is_within_optional_range(
                m.starts_at.as_deref(),
                m.ends_at.as_deref(),
                now_utc,
                cfg.server_tz_offset_secs,
            )
        {
            continue;
        }
        match m.media_type {
            BreakMediaType::Image => {
                let fname = local_media_filename(&m.id, &m.file_name);
                if guard.cache_dir.join(&fname).exists() {
                    items.push(json!({
                        "kind": "image",
                        "title": m.title,
                        "url": format!("/media/{fname}"),
                        "duration_secs": m.duration_secs,
                        "indicator": null,
                    }));
                }
            }
            BreakMediaType::Video => {
                let fname = local_media_filename(&m.id, &m.file_name);
                if guard.cache_dir.join(&fname).exists() {
                    items.push(json!({
                        "kind": "video",
                        "title": m.title,
                        "url": format!("/media/{fname}"),
                        "duration_secs": m.duration_secs,
                        "indicator": format!("🎬 {}", m.title),
                    }));
                }
            }
            BreakMediaType::Presentation => {
                let total = m.slides.len();
                for s in &m.slides {
                    let fname = local_slide_filename(&m.id, s.index);
                    if guard.cache_dir.join(&fname).exists() {
                        items.push(json!({
                            "kind": "image",
                            "title": m.title,
                            "url": format!("/media/{fname}"),
                            "duration_secs": m.duration_secs,
                            "indicator": format!("{} — Slayt {} / {}", m.title, s.index, total),
                        }));
                    }
                }
            }
        }
    }

    let tickers: Vec<String> = cfg
        .tickers
        .iter()
        .filter(|t| {
            t.enabled
                && is_within_optional_range(
                    t.starts_at.as_deref(),
                    t.ends_at.as_deref(),
                    now_utc,
                    cfg.server_tz_offset_secs,
                )
        })
        .map(|t| t.text.clone())
        .collect();

    let (break_label, ends_at_ms, should_close) = match &guard.active_window {
        Some(w) => {
            let dismissed = guard.dismissed_slot_key.as_deref() == Some(w.slot_key.as_str());
            (w.label.clone(), w.ends_at_ms, dismissed)
        }
        None => ("Teneffüs Saati".to_string(), 0, true),
    };

    json!({
        "server_now_ms": now_ms,
        "ends_at_ms": ends_at_ms,
        "should_close": should_close,
        "break_label": break_label,
        "school_name": cfg.settings.school_name,
        "theme": cfg.settings.theme,
        "ticker_speed": cfg.settings.ticker_speed,
        "video_muted": cfg.settings.video_muted,
        "show_clock": cfg.settings.show_clock,
        "show_countdown": cfg.settings.show_countdown,
        "allow_teacher_dismiss": cfg.settings.allow_teacher_dismiss,
        "tickers": tickers,
        "items": items,
    })
    .to_string()
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        _ => "application/octet-stream",
    }
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn serve_local_media_file(
    stream: &mut TcpStream,
    path: &Path,
    range_header: Option<&str>,
) -> std::io::Result<()> {
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return write_http_response(stream, "404 Not Found", "text/plain", b"Not Found").await;
    };
    let meta = file.metadata().await?;
    let total = meta.len();
    let mime = mime_for_path(path);

    if let Some(range) = range_header.and_then(|r| parse_byte_range(r, total)) {
        let (start, end) = range;
        let len = end - start + 1;
        let header = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(header.as_bytes()).await?;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let mut remaining = len;
        let mut buf = vec![0u8; 64 * 1024];
        while remaining > 0 {
            let to_read = remaining.min(buf.len() as u64) as usize;
            let n = file.read(&mut buf[..to_read]).await?;
            if n == 0 {
                break;
            }
            stream.write_all(&buf[..n]).await?;
            remaining -= n as u64;
        }
        return stream.flush().await;
    }

    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes()).await?;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n]).await?;
    }
    stream.flush().await
}

/// `Range: bytes=start-end` başlığını ayrıştırır.
pub fn parse_byte_range(header: &str, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    let rest = header.trim().strip_prefix("bytes=")?;
    let first = rest.split(',').next()?.trim();
    let (s_str, e_str) = first.split_once('-')?;
    let start = if s_str.is_empty() {
        let suffix: u64 = e_str.parse().ok()?;
        total.saturating_sub(suffix)
    } else {
        s_str.parse().ok()?
    };
    let end = if e_str.is_empty() || s_str.is_empty() {
        total - 1
    } else {
        e_str.parse::<u64>().ok()?.min(total - 1)
    };
    if start <= end && start < total {
        Some((start, end))
    } else {
        None
    }
}

// ============================================================================
// Platform İzole Kiosk Tarayıcı Başlatıcı
// ============================================================================

#[cfg(target_os = "linux")]
fn find_linux_browser() -> Option<(String, bool)> {
    let candidates = [
        ("chromium", true),
        ("chromium-browser", true),
        ("google-chrome", true),
        ("firefox-esr", false),
        ("firefox", false),
    ];
    let path_var = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/usr/local/bin:/bin".into());
    for (bin, is_chromium) in candidates {
        for dir in std::env::split_paths(&path_var) {
            let full = dir.join(bin);
            if full.is_file() {
                return Some((full.to_string_lossy().to_string(), is_chromium));
            }
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn spawn_kiosk_browser(url: &str, session: &SessionInfo) -> Result<Child, String> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let (browser, is_chromium) = find_linux_browser()
        .ok_or_else(|| "Sistemde desteklenen tarayıcı (chromium / firefox) bulunamadı.".to_string())?;

    let uid_tag = session.uid.unwrap_or(0);
    let profile_dir = format!("/tmp/etap-mys-kiosk-{uid_tag}");
    let _ = std::fs::create_dir_all(&profile_dir);
    let _ = std::fs::set_permissions(&profile_dir, std::fs::Permissions::from_mode(0o700));
    if session.uid.is_some() || session.gid.is_some() {
        let _ = std::os::unix::fs::chown(&profile_dir, session.uid, session.gid);
    }

    let mut cmd = Command::new(&browser);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if is_chromium {
        cmd.args([
            "--kiosk",
            "--no-first-run",
            "--disable-infobars",
            "--disable-session-crashed-bubble",
            "--autoplay-policy=no-user-gesture-required",
            &format!("--user-data-dir={profile_dir}"),
            &format!("--app={url}"),
        ]);
    } else {
        cmd.args(["--kiosk", "--new-instance", "--profile", &profile_dir, url]);
    }

    let runtime_dir = session
        .xdg_runtime_dir
        .clone()
        .or_else(|| session.uid.map(|u| format!("/run/user/{u}")));

    if let Some(ref d) = session.display {
        cmd.env("DISPLAY", d);
    } else {
        cmd.env("DISPLAY", ":0");
    }
    if let Some(ref xa) = session.xauthority {
        cmd.env("XAUTHORITY", xa);
    }
    if let Some(ref xdg) = runtime_dir {
        cmd.env("XDG_RUNTIME_DIR", xdg);
        cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={xdg}/bus"));
        if Path::new(&format!("{xdg}/wayland-0")).exists() {
            cmd.env("WAYLAND_DISPLAY", "wayland-0");
        }
    }
    if let Some(ref home) = session.home_dir {
        cmd.env("HOME", home);
    }
    if let Some(ref user) = session.active_user {
        cmd.env("USER", user);
    }
    if let (Some(uid), Some(gid)) = (session.uid, session.gid) {
        cmd.uid(uid).gid(gid);
    }

    tracing::debug!(%browser, %url, "Linux kiosk tarayıcı başlatılıyor");
    cmd.spawn()
        .map_err(|e| format!("Tarayıcı başlatılamadı ({browser}): {e}"))
}

#[cfg(target_os = "windows")]
fn find_windows_browser() -> Option<(PathBuf, &'static str)> {
    let candidates = [
        (r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", "edge"),
        (r"C:\Program Files\Microsoft\Edge\Application\msedge.exe", "edge"),
        (r"C:\Program Files\Google\Chrome\Application\chrome.exe", "chrome"),
        (r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe", "chrome"),
        (r"C:\Program Files\Mozilla Firefox\firefox.exe", "firefox"),
    ];
    for (p, kind) in candidates {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some((pb, kind));
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn spawn_kiosk_browser(url: &str, _session: &SessionInfo) -> Result<Child, String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let (browser, kind) = find_windows_browser()
        .ok_or_else(|| "Windows'ta Edge/Chrome/Firefox tarayıcısı bulunamadı.".to_string())?;
    let profile_dir = std::env::temp_dir().join("etap-mys-kiosk-profile");
    let _ = std::fs::create_dir_all(&profile_dir);
    let profile_str = profile_dir.to_string_lossy().to_string();

    let mut cmd = Command::new(&browser);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);

    match kind {
        "edge" => {
            cmd.args([
                "--kiosk",
                url,
                "--edge-kiosk-type=fullscreen",
                "--no-first-run",
                "--autoplay-policy=no-user-gesture-required",
                &format!("--user-data-dir={profile_str}"),
            ]);
        }
        "chrome" => {
            cmd.args([
                "--kiosk",
                "--no-first-run",
                "--disable-infobars",
                "--autoplay-policy=no-user-gesture-required",
                &format!("--user-data-dir={profile_str}"),
                &format!("--app={url}"),
            ]);
        }
        _ => {
            cmd.args(["--kiosk", "--new-instance", "--profile", &profile_str, url]);
        }
    }

    cmd.spawn()
        .map_err(|e| format!("Tarayıcı başlatılamadı: {e}"))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn spawn_kiosk_browser(_url: &str, _session: &SessionInfo) -> Result<Child, String> {
    Err("Bu platformda kiosk tarayıcı desteklenmiyor.".to_string())
}

fn kill_kiosk_child(child: &mut Child) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// İzole kiosk profil klasörüyle çalışan tarayıcı süreçlerini temizler
/// (öğretmenin kendi tarayıcı pencerelerine dokunmaz).
fn cleanup_platform_kiosk_processes() {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Command;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -like '*etap-mys-kiosk-profile*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    #[cfg(target_os = "linux")]
    {
        use std::process::Command;
        let _ = Command::new("pkill")
            .args(["-f", "/tmp/etap-mys-kiosk-"])
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{BreakScheduleSlot, ManualBreakOverride, SignageSettings, TargetType};

    #[test]
    fn test_find_active_break_window_schedule_and_manual() {
        // 2026-12-30 Çarşamba (Weekday::Wed -> bit 4), UTC 06:15 = UTC+3 09:15
        let now_utc = DateTime::parse_from_rfc3339("2026-12-30T06:15:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let cfg = BoardSignageConfig {
            server_time_utc: now_utc.to_rfc3339(),
            server_tz_offset_secs: 10800,
            settings: SignageSettings::default(),
            lockscreen_posters: vec![],
            break_schedules: vec![BreakScheduleSlot {
                id: "s1".to_string(),
                label: "1. Teneffüs".to_string(),
                days_mask: 31, // Pzt-Cum
                start_time: "09:10".to_string(),
                end_time: "09:20".to_string(),
                target_type: TargetType::All,
                target_id: None,
                enabled: true,
                created_at: now_utc.to_rfc3339(),
            }],
            break_media: vec![],
            tickers: vec![],
            manual_override: None,
        };

        let win = find_active_break_window(&cfg, now_utc).expect("aktif teneffüs bulunmalı");
        assert_eq!(win.label, "1. Teneffüs");
        let expected_end = DateTime::parse_from_rfc3339("2026-12-30T06:20:00Z")
            .unwrap()
            .timestamp_millis();
        assert_eq!(win.ends_at_ms, expected_end);

        // Manuel override öncelikli olmalı
        let mut cfg2 = cfg.clone();
        cfg2.manual_override = Some(ManualBreakOverride {
            active: true,
            label: "Özel Duyuru".to_string(),
            ends_at_utc: "2026-12-30T06:30:00Z".to_string(),
            target_type: TargetType::All,
            target_id: None,
        });
        let win2 = find_active_break_window(&cfg2, now_utc).expect("manuel override bulunmalı");
        assert_eq!(win2.label, "Özel Duyuru");
    }

    #[test]
    fn test_parse_byte_range() {
        assert_eq!(parse_byte_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_byte_range("bytes=500-", 1000), Some((500, 999)));
        assert_eq!(parse_byte_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_byte_range("bytes=1000-1200", 1000), None);
    }
}
