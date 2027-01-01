//! ETAP MYS ortak iletişim protokolü ve doğrulama kuralları.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Bir duyuru metninde izin verilen en fazla Unicode karakter sayısı.
pub const MAX_ANNOUNCEMENT_CHARS: usize = 1000;
/// Bir duyuruya eklenebilecek en fazla hızlı cevap sayısı.
pub const MAX_QUICK_REPLIES: usize = 6;
/// Bir hızlı cevap seçeneğinde izin verilen en fazla Unicode karakter sayısı.
pub const MAX_QUICK_REPLY_CHARS: usize = 40;
/// Cevapsız (sadece okundu onaylı) duyuru penceresi zaman aşımı (saniye).
pub const TIMEOUT_ACK_ONLY_SECS: u32 = 30;
/// Cevaplı (Evet/Hayır veya Serbest Cevap) duyuru penceresi zaman aşımı (saniye).
pub const TIMEOUT_REPLY_SECS: u32 = 300;
/// Varsayılan hızlı cevap seçenekleri.
pub const DEFAULT_QUICK_REPLIES: &[&str] =
    &["Tamam", "Geliyorum", "Ders bitince", "Müsait değilim"];
/// Kayan duyuru bandı metin karakter sınırı.
pub const MAX_TICKER_CHARS: usize = 300;
/// Yerel ağda otomatik sunucu keşfi (UDP Broadcast) için varsayılan port.
pub const DISCOVERY_UDP_PORT: u16 = 8081;
/// Otomatik keşif istek sabit başlığı.
pub const DISCOVERY_REQ_MAGIC: &str = "ETAP_MYS_DISCOVER_V1";
/// Otomatik keşif yanıt sabit başlığı.
pub const DISCOVERY_RESP_MAGIC: &str = "ETAP_MYS_SERVER_V1";

/// Tahta ajanının yerel ağa yayınladığı UDP sunucu keşif isteği.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRequest {
    pub magic: String,
    pub nonce: String,
}

/// Merkezi sunucunun keşif isteğine döndüğü doğrulanabilir yanıt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryResponse {
    pub magic: String,
    pub nonce: String,
    pub ws_port: u16,
    pub ws_path: String,
    #[serde(default)]
    pub use_tls: bool,
    pub token_proof: String,
}

/// `AGENT_TOKEN` ağda açık taşınmadan doğrulanabilmesi için SHA-256 giriş dizesini oluşturur.
pub fn discovery_proof_payload(nonce: &str, token: &str) -> String {
    format!("etap-mys-discovery:{nonce}:{token}")
}
/// Hem sunucu canlı önizlemesi hem de ajan kiosk oynatıcısı tarafından paylaşılan tam ekran pano HTML'i.
pub const SIGNAGE_PLAYER_HTML: &str = include_str!("../assets/signage_player.html");

/// Protokol doğrulama ve ayrıştırma hataları.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("Duyuru metni boş olamaz.")]
    EmptyAnnouncementBody,
    #[error("Duyuru metni en fazla {max} karakter olabilir (girilen: {actual}).")]
    AnnouncementTooLong { max: usize, actual: usize },
    #[error("En fazla {max} hızlı cevap eklenebilir (girilen: {actual}).")]
    TooManyQuickReplies { max: usize, actual: usize },
    #[error("Hızlı cevap metni boş olamaz.")]
    EmptyQuickReply,
    #[error("Hızlı cevap en fazla {max} karakter olabilir (girilen: {actual}).")]
    QuickReplyTooLong { max: usize, actual: usize },
    #[error("Geçersiz cevap türü: {0}")]
    InvalidReplyType(String),
    #[error("Geçersiz teslimat durumu: {0}")]
    InvalidDeliveryStatus(String),
    #[error("Geçersiz MAC adresi: {0}")]
    InvalidMacAddress(String),
}

/// Duyurunun öğretmenden beklediği yanıt türü.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplyType {
    AckOnly,
    YesNo,
    FreeText,
}

impl ReplyType {
    /// Cevap türüne göre varsayılan popup zaman aşımı süresini (saniye) döndürür.
    pub fn default_timeout_secs(&self) -> u32 {
        match self {
            ReplyType::AckOnly => TIMEOUT_ACK_ONLY_SECS,
            ReplyType::YesNo | ReplyType::FreeText => TIMEOUT_REPLY_SECS,
        }
    }

    /// Veritabanı ve metin serileştirme için sabit dize karşılığını döndürür.
    pub fn as_str(&self) -> &'static str {
        match self {
            ReplyType::AckOnly => "AckOnly",
            ReplyType::YesNo => "YesNo",
            ReplyType::FreeText => "FreeText",
        }
    }
}

impl FromStr for ReplyType {
    type Err = ProtocolError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "AckOnly" => Ok(ReplyType::AckOnly),
            "YesNo" => Ok(ReplyType::YesNo),
            "FreeText" => Ok(ReplyType::FreeText),
            other => Err(ProtocolError::InvalidReplyType(other.to_string())),
        }
    }
}

impl fmt::Display for ReplyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Bir tahtaya gönderilen duyurunun teslimat ve yanıt durumu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryStatus {
    Pending,
    Unreachable,
    NoActiveSession,
    ScreenLocked,
    Read,
    Replied,
    Dismissed,
    TimedOut,
}

impl DeliveryStatus {
    /// Web paneli ve CSV çıktısı için Türkçe durum etiketi döndürür.
    pub fn label_tr(&self) -> &'static str {
        match self {
            DeliveryStatus::Pending => "Bekleniyor",
            DeliveryStatus::Unreachable => "Ulaşılamadı",
            DeliveryStatus::NoActiveSession => "Oturum Yok",
            DeliveryStatus::ScreenLocked => "Ekran Kilitli",
            DeliveryStatus::Read => "Okundu",
            DeliveryStatus::Replied => "Cevaplandı",
            DeliveryStatus::Dismissed => "Kapatıldı",
            DeliveryStatus::TimedOut => "Süre Doldu",
        }
    }

    /// Veritabanı ve metin serileştirme için sabit dize karşılığını döndürür.
    pub fn as_str(&self) -> &'static str {
        match self {
            DeliveryStatus::Pending => "Pending",
            DeliveryStatus::Unreachable => "Unreachable",
            DeliveryStatus::NoActiveSession => "NoActiveSession",
            DeliveryStatus::ScreenLocked => "ScreenLocked",
            DeliveryStatus::Read => "Read",
            DeliveryStatus::Replied => "Replied",
            DeliveryStatus::Dismissed => "Dismissed",
            DeliveryStatus::TimedOut => "TimedOut",
        }
    }
}

impl FromStr for DeliveryStatus {
    type Err = ProtocolError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "Pending" => Ok(DeliveryStatus::Pending),
            "Unreachable" => Ok(DeliveryStatus::Unreachable),
            "NoActiveSession" => Ok(DeliveryStatus::NoActiveSession),
            "ScreenLocked" => Ok(DeliveryStatus::ScreenLocked),
            "Read" => Ok(DeliveryStatus::Read),
            "Replied" => Ok(DeliveryStatus::Replied),
            "Dismissed" => Ok(DeliveryStatus::Dismissed),
            "TimedOut" => Ok(DeliveryStatus::TimedOut),
            other => Err(ProtocolError::InvalidDeliveryStatus(other.to_string())),
        }
    }
}

impl fmt::Display for DeliveryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Tahtaya gönderilebilecek uzaktan cihaz güç ve oturum kontrolü komutları.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceControlAction {
    Shutdown,
    Reboot,
    CancelShutdown,
    LockScreen,
    Logout,
}

impl DeviceControlAction {
    /// Web paneli ve günlükler için Türkçe eylem etiketi döndürür.
    pub fn label_tr(&self) -> &'static str {
        match self {
            DeviceControlAction::Shutdown => "Kapat",
            DeviceControlAction::Reboot => "Yeniden Başlat",
            DeviceControlAction::CancelShutdown => "Kapatmayı İptal Et",
            DeviceControlAction::LockScreen => "Ekranı Kilitle",
            DeviceControlAction::Logout => "Oturumu Kapat",
        }
    }
}

/// Bir tahtaya gönderilen cihaz kontrol komutunun canlı sonucu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceControlStatus {
    pub command_id: String,
    pub board_id: String,
    pub board_name: String,
    pub action: DeviceControlAction,
    pub ok: bool,
    pub error: Option<String>,
    pub updated_at: String,
}

/// Bir tahta için gönderilen Wake-on-LAN işleminin sonucu (sunucu + VLAN rölesi).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WolDispatchResult {
    pub request_id: String,
    pub board_id: String,
    pub board_name: String,
    pub mac_address: Option<String>,
    pub sent_from_server: bool,
    pub relay_board_id: Option<String>,
    pub relay_board_name: Option<String>,
    pub relay_ok: Option<bool>,
    pub error: Option<String>,
    pub updated_at: String,
}

/// Tahta ajanından merkezi sunucuya gönderilen WebSocket mesajları.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AgentToServer {
    Register {
        board_id: String,
        board_name: String,
        hostname: String,
        active_user: Option<String>,
        is_locked: bool,
        agent_version: String,
        #[serde(default)]
        mac_address: Option<String>,
        #[serde(default)]
        broadcast_ip: Option<String>,
        #[serde(default)]
        subnet_cidr: Option<String>,
    },
    Heartbeat {
        active_user: Option<String>,
        is_locked: bool,
    },
    AnnouncementResult {
        announcement_id: String,
        status: DeliveryStatus,
        reply_text: Option<String>,
        teacher_name: Option<String>,
        responded_at: String,
    },
    FileTransferResult {
        transfer_id: String,
        ok: bool,
        saved_path: Option<String>,
        error: Option<String>,
    },
    SignageStatus {
        lockscreen_active_id: Option<String>,
        lockscreen_error: Option<String>,
        break_board_active: bool,
        break_board_error: Option<String>,
        last_sync_at: String,
    },
    DeviceControlResult {
        command_id: String,
        action: DeviceControlAction,
        ok: bool,
        error: Option<String>,
    },
    WolRelayResult {
        request_id: String,
        target_board_id: String,
        ok: bool,
        error: Option<String>,
    },
    VncError {
        session_id: String,
        error: String,
    },
}

/// Merkezi sunucudan tahta ajanına gönderilen WebSocket mesajları.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ServerToAgent {
    Registered {
        server_time: String,
    },
    ShowAnnouncement {
        announcement_id: String,
        body: String,
        reply_type: ReplyType,
        important: bool,
        quick_replies: Vec<String>,
        timeout_secs: u32,
    },
    VoiceStart {
        session_id: String,
        sample_rate: u32,
        channels: u16,
        chime: bool,
        #[serde(default)]
        playback_mode: AudioPlaybackMode,
        #[serde(default)]
        title: Option<String>,
    },
    VoiceStop {
        session_id: String,
    },
    PlayAudioClip {
        clip_id: String,
        download_path: String,
        sha256: String,
        chime: bool,
        #[serde(default)]
        playback_mode: AudioPlaybackMode,
        #[serde(default)]
        title: Option<String>,
    },
    SaveDesktopFile {
        transfer_id: String,
        file_name: String,
        download_path: String,
        sha256: String,
        overwrite: bool,
    },
    CaptureScreenshot {
        request_id: String,
        max_width: u32,
        quality: u8,
    },
    SignageSync(Box<BoardSignageConfig>),
    DeviceControl {
        command_id: String,
        action: DeviceControlAction,
        delay_secs: u32,
        message: Option<String>,
    },
    SendWol {
        request_id: String,
        target_board_id: String,
        mac_address: String,
        broadcast_ip: Option<String>,
    },
    StartVnc {
        session_id: String,
        view_only: bool,
    },
    StopVnc {
        session_id: String,
    },
    Ping,
}

/// Sesli mesaj veya canlı anonsun tahtada nasıl oynatılacağı.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioPlaybackMode {
    /// Tahtada hoparlörden hemen arka planda otomatik çalar.
    #[default]
    AutoPlay,
    /// Tahta ekranında etkileşimli oynatıcı veya canlı anons kontrol penceresi gösterir.
    Player,
}

/// `popup` ikilisinin ses oynatıcı / canlı anons modunda açılması için yapılandırma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioPlayerKind {
    /// Kayıtlı WAV ses mesajı oynatıcısı (▶ Oynat / ⏸ Duraklat / ↺ Baştan / ✕ Kapat).
    Clip {
        wav_path: String,
        #[serde(default = "default_voice_chime")]
        chime: bool,
    },
    /// Canlı mikrofon anonsu göstergesi ve yerel susturma penceresi.
    Live {
        session_id: String,
    },
}

/// `PopupInput` içinde ses oynatıcı pencere bilgisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioPlayerSpec {
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    pub mode: AudioPlayerKind,
}

/// Web paneli canlı sesli anons durumu (REST `/api/voice/status` ve `/ws/ui`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VoiceState {
    pub active: bool,
    pub session_id: Option<String>,
    pub started_by: Option<String>,
    pub board_ids: Vec<String>,
    pub started_at: Option<String>,
}

/// Yönetici Web UI'dan `/ws/voice` WebSocket bağlantısına gönderilen kontrol mesajları.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum VoiceClientControl {
    Start {
        board_ids: Vec<String>,
        #[serde(default = "default_voice_sample_rate")]
        sample_rate: u32,
        #[serde(default = "default_voice_chime")]
        chime: bool,
        #[serde(default)]
        playback_mode: AudioPlaybackMode,
    },
    Stop,
}

fn default_voice_sample_rate() -> u32 {
    16_000
}

fn default_voice_chime() -> bool {
    true
}

/// Bir tahtaya gönderilen masaüstü dosyasının canlı teslimat durumu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileTransferStatus {
    pub transfer_id: String,
    pub board_id: String,
    pub board_name: String,
    pub file_name: String,
    pub ok: bool,
    pub saved_path: Option<String>,
    pub error: Option<String>,
    pub updated_at: String,
}

/// Bilgisayar/tahta grubu tanımı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub created_at: String,
}

/// Bir tahtanın önbellekteki son ekran görüntüsü üst verisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotMeta {
    pub board_id: String,
    pub captured_at: String,
    pub width: u32,
    pub height: u32,
    pub size_bytes: usize,
    pub is_locked: bool,
    pub error: Option<String>,
}

// ============================================================================
// Duyuru Panosu (Kilit Ekranı) & Teneffüs Panosu Veri Modelleri
// ============================================================================

/// Pano içeriklerinin hedef tahta kapsamı (`all`, `group`, `board`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TargetType {
    #[default]
    All,
    Group,
    Board,
}

impl TargetType {
    pub fn as_str(&self) -> &'static str {
        match self {
            TargetType::All => "all",
            TargetType::Group => "group",
            TargetType::Board => "board",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "group" => TargetType::Group,
            "board" => TargetType::Board,
            _ => TargetType::All,
        }
    }
}

/// Hedef kapsamının belirli bir tahta ve grubuyla eşleşip eşleşmediğini kontrol eder.
pub fn target_matches_board(
    target_type: &TargetType,
    target_id: Option<&str>,
    board_id: &str,
    board_group_id: Option<&str>,
) -> bool {
    match target_type {
        TargetType::All => true,
        TargetType::Group => match (target_id, board_group_id) {
            (Some(tid), Some(gid)) => tid == gid,
            _ => false,
        },
        TargetType::Board => target_id == Some(board_id),
    }
}

/// Kilit ekranına tarih aralıklı basılacak duyuru görseli.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockscreenPoster {
    pub id: String,
    pub title: String,
    pub file_name: String,
    pub mime_type: String,
    pub sha256: String,
    pub download_path: String,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub priority: i32,
    pub target_type: TargetType,
    pub target_id: Option<String>,
    pub enabled: bool,
    pub created_by: String,
    pub created_at: String,
}

/// Teneffüs / zil programı zaman dilimi (`days_mask`: Pzt=1, Sal=2, Çar=4, Per=8, Cum=16, Cmt=32, Paz=64).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakScheduleSlot {
    pub id: String,
    pub label: String,
    pub days_mask: u8,
    pub start_time: String,
    pub end_time: String,
    pub target_type: TargetType,
    pub target_id: Option<String>,
    pub enabled: bool,
    pub created_at: String,
}

/// Teneffüs panosunda oynatılacak medya türü.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BreakMediaType {
    Image,
    Video,
    Presentation,
}

impl BreakMediaType {
    pub fn as_str(&self) -> &'static str {
        match self {
            BreakMediaType::Image => "image",
            BreakMediaType::Video => "video",
            BreakMediaType::Presentation => "presentation",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "video" => BreakMediaType::Video,
            "presentation" => BreakMediaType::Presentation,
            _ => BreakMediaType::Image,
        }
    }
}

/// Sunumlardan (PDF/PPTX/ODP) sunucu tarafında üretilen tek bir slayt görseli.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlideAsset {
    pub index: u32,
    pub download_path: String,
    pub sha256: String,
}

/// Teneffüs panosunda gösterilecek medya öğesi (resim, video veya sunum).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakMediaItem {
    pub id: String,
    pub title: String,
    pub media_type: BreakMediaType,
    pub file_name: String,
    pub mime_type: String,
    pub sha256: String,
    pub download_path: String,
    pub duration_secs: u32,
    pub slide_count: u32,
    #[serde(default)]
    pub slides: Vec<SlideAsset>,
    pub sort_order: i32,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub target_type: TargetType,
    pub target_id: Option<String>,
    pub enabled: bool,
    pub created_by: String,
    pub created_at: String,
}

/// Teneffüs panosu alt şeridindeki kayan duyuru öğesi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickerItem {
    pub id: String,
    pub text: String,
    pub priority: i32,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub target_type: TargetType,
    pub target_id: Option<String>,
    pub enabled: bool,
    pub created_by: String,
    pub created_at: String,
}

/// Genel Duyuru & Teneffüs Panosu ayarları.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignageSettings {
    #[serde(default = "default_school_name")]
    pub school_name: String,
    #[serde(default = "default_ticker_speed")]
    pub ticker_speed: String,
    #[serde(default = "default_true")]
    pub video_muted: bool,
    #[serde(default = "default_true")]
    pub show_clock: bool,
    #[serde(default = "default_true")]
    pub show_countdown: bool,
    #[serde(default = "default_true")]
    pub allow_teacher_dismiss: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_true")]
    pub lockscreen_enabled: bool,
    #[serde(default = "default_true")]
    pub break_board_enabled: bool,
}

fn default_school_name() -> String {
    "ETAP Akıllı Tahta Panosu".to_string()
}
fn default_ticker_speed() -> String {
    "normal".to_string()
}
fn default_theme() -> String {
    "dark".to_string()
}
fn default_true() -> bool {
    true
}

impl Default for SignageSettings {
    fn default() -> Self {
        Self {
            school_name: default_school_name(),
            ticker_speed: default_ticker_speed(),
            video_muted: true,
            show_clock: true,
            show_countdown: true,
            allow_teacher_dismiss: true,
            theme: default_theme(),
            lockscreen_enabled: true,
            break_board_enabled: true,
        }
    }
}

/// Yöneticinin teneffüs panosunu manuel olarak başlatıp durdurması için geçici komut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManualBreakOverride {
    pub active: bool,
    pub label: String,
    pub ends_at_utc: String,
    pub target_type: TargetType,
    pub target_id: Option<String>,
}

/// Sunucunun bir tahtaya gönderdiği tam pano & teneffüs yapılandırma paketi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSignageConfig {
    pub server_time_utc: String,
    pub server_tz_offset_secs: i32,
    pub settings: SignageSettings,
    pub lockscreen_posters: Vec<LockscreenPoster>,
    pub break_schedules: Vec<BreakScheduleSlot>,
    pub break_media: Vec<BreakMediaItem>,
    pub tickers: Vec<TickerItem>,
    pub manual_override: Option<ManualBreakOverride>,
}

/// Sunucuda kurulu sunum dönüştürücü araçlarının durumu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignageCapabilities {
    pub pdf_converter: Option<String>,
    pub office_converter: Option<String>,
}

/// Bir tahtanın son bildirdiği kilit ekranı ve teneffüs panosu çalışma durumu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignageBoardStatus {
    pub board_id: String,
    pub board_name: String,
    pub lockscreen_active_id: Option<String>,
    pub lockscreen_error: Option<String>,
    pub break_board_active: bool,
    pub break_board_error: Option<String>,
    pub last_sync_at: String,
}

/// `"HH:MM"` saat dizesini gün içi dakika değerine (`0..=1439`) ayrıştırır.
pub fn parse_hhmm_to_minutes(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    if h_str.len() != 2 || m_str.len() != 2 {
        return None;
    }
    let h = h_str.parse::<u32>().ok()?;
    let m = m_str.parse::<u32>().ok()?;
    if h >= 24 || m >= 60 {
        return None;
    }
    Some(h * 60 + m)
}

/// Yönetici Web UI istemcilerine `/ws/ui` üzerinden yayınlanan canlı olaylar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum UiEvent {
    BoardUpdated(BoardSummary),
    AnnouncementCreated(AnnouncementSummary),
    AnnouncementDeleted { id: String },
    DeliveryUpdated(DeliveryRecord),
    VoiceStateChanged(VoiceState),
    FileTransferUpdated(FileTransferStatus),
    GroupsUpdated(Vec<BoardGroup>),
    ScreenshotUpdated(ScreenshotMeta),
    SignageUpdated,
    SignageBoardStatusUpdated(SignageBoardStatus),
    DeviceControlUpdated(DeviceControlStatus),
    WolResultUpdated(WolDispatchResult),
}

/// Web paneli cihaz listesi ve API yanıtlarında kullanılan tahta özeti.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardSummary {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub ip: String,
    pub active_user: Option<String>,
    pub is_locked: bool,
    pub online: bool,
    #[serde(default)]
    pub agent_version: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub group_name: Option<String>,
    #[serde(default)]
    pub group_color: Option<String>,
    #[serde(default)]
    pub mac_address: Option<String>,
    #[serde(default)]
    pub broadcast_ip: Option<String>,
    #[serde(default)]
    pub subnet_cidr: Option<String>,
    pub last_seen_at: String,
    pub created_at: String,
}

/// Gönderilen duyurunun özet bilgisi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncementSummary {
    pub id: String,
    pub body: String,
    pub reply_type: ReplyType,
    pub important: bool,
    pub quick_replies: Vec<String>,
    #[serde(default)]
    pub timeout_secs: u32,
    pub created_by: String,
    pub created_at: String,
}

/// Bir tahtaya ait duyuru teslimat ve cevap kaydı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRecord {
    pub announcement_id: String,
    pub board_id: String,
    pub board_name_snapshot: String,
    pub teacher_name: Option<String>,
    pub status: DeliveryStatus,
    pub reply_text: Option<String>,
    pub sent_at: String,
    pub updated_at: String,
}

/// `agent` tarafından `popup` sürecinin stdin'ine yazılan JSON girişi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupInput {
    pub announcement_id: String,
    pub body: String,
    pub reply_type: ReplyType,
    pub important: bool,
    pub quick_replies: Vec<String>,
    pub timeout_secs: u32,
    #[serde(default)]
    pub audio_player: Option<AudioPlayerSpec>,
}

/// `popup` sürecinin stdout'a yazdığı JSON yanıtı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupOutput {
    pub status: DeliveryStatus,
    pub reply_text: Option<String>,
}

/// Sunucunun istemci ajanına döndürdüğü güncelleme kontrol yanıtı.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResponse {
    pub latest_version: String,
    pub download_path: String,
    pub file_name: String,
    pub sha256: String,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Basit semver (`MAJOR.MINOR.PATCH`) karşılaştırması: `latest > current` ise `true`.
pub fn semver_is_newer(current: &str, latest: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let s = s.trim().trim_start_matches('v');
        let core = s.split('-').next()?;
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        Some((major, minor, patch))
    };
    match (parse(current), parse(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Duyuru metnini baştaki/sondaki boşluklardan arındırır, boşluk ve karakter sınırını doğrular.
pub fn validate_announcement_body(body: &str) -> Result<String, ProtocolError> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(ProtocolError::EmptyAnnouncementBody);
    }
    let char_count = trimmed.chars().count();
    if char_count > MAX_ANNOUNCEMENT_CHARS {
        return Err(ProtocolError::AnnouncementTooLong {
            max: MAX_ANNOUNCEMENT_CHARS,
            actual: char_count,
        });
    }
    Ok(trimmed.to_string())
}

/// Hızlı cevap listesini sayı, boşluk ve Unicode karakter sınırı açısından doğrular.
pub fn validate_quick_replies(replies: &[String]) -> Result<Vec<String>, ProtocolError> {
    if replies.len() > MAX_QUICK_REPLIES {
        return Err(ProtocolError::TooManyQuickReplies {
            max: MAX_QUICK_REPLIES,
            actual: replies.len(),
        });
    }
    let mut validated = Vec::with_capacity(replies.len());
    for item in replies {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            return Err(ProtocolError::EmptyQuickReply);
        }
        let char_count = trimmed.chars().count();
        if char_count > MAX_QUICK_REPLY_CHARS {
            return Err(ProtocolError::QuickReplyTooLong {
                max: MAX_QUICK_REPLY_CHARS,
                actual: char_count,
            });
        }
        validated.push(trimmed.to_string());
    }
    Ok(validated)
}

/// MAC adresini doğrular ve büyük harfli `AA:BB:CC:DD:EE:FF` biçimine dönüştürür.
pub fn normalize_mac_address(raw: &str) -> Result<String, ProtocolError> {
    let hex_only: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.' | ' '))
        .collect();
    if hex_only.len() != 12 || !hex_only.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ProtocolError::InvalidMacAddress(raw.trim().to_string()));
    }
    let upper = hex_only.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    Ok(format!(
        "{}{}:{}{}:{}{}:{}{}:{}{}:{}{}",
        bytes[0] as char,
        bytes[1] as char,
        bytes[2] as char,
        bytes[3] as char,
        bytes[4] as char,
        bytes[5] as char,
        bytes[6] as char,
        bytes[7] as char,
        bytes[8] as char,
        bytes[9] as char,
        bytes[10] as char,
        bytes[11] as char,
    ))
}

/// Verilen MAC adresi için 102 baytlık Wake-on-LAN sihirli paketi (`6 × 0xFF + 16 × MAC`) üretir.
pub fn build_wol_magic_packet(mac: &str) -> Result<[u8; 102], ProtocolError> {
    let normalized = normalize_mac_address(mac)?;
    let mut mac_bytes = [0u8; 6];
    for (idx, part) in normalized.split(':').enumerate() {
        mac_bytes[idx] = u8::from_str_radix(part, 16)
            .map_err(|_| ProtocolError::InvalidMacAddress(mac.trim().to_string()))?;
    }
    let mut packet = [0u8; 102];
    packet[0..6].fill(0xFF);
    for i in 0..16 {
        packet[6 + i * 6..12 + i * 6].copy_from_slice(&mac_bytes);
    }
    Ok(packet)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn test_agent_and_server_messages_json_roundtrip() {
        let messages_to_server = vec![
            AgentToServer::Register {
                board_id: "board-10a".to_string(),
                board_name: "10-A".to_string(),
                hostname: "etap-10a".to_string(),
                active_user: Some("ogretmen1".to_string()),
                is_locked: false,
                agent_version: "0.1.0".to_string(),
                mac_address: Some("AA:BB:CC:DD:EE:FF".to_string()),
                broadcast_ip: Some("192.168.1.255".to_string()),
                subnet_cidr: Some("192.168.1.0/24".to_string()),
            },
            AgentToServer::Heartbeat {
                active_user: None,
                is_locked: true,
            },
            AgentToServer::AnnouncementResult {
                announcement_id: "ann-1".to_string(),
                status: DeliveryStatus::Replied,
                reply_text: Some("Geliyorum".to_string()),
                teacher_name: Some("Ahmet Yılmaz".to_string()),
                responded_at: "2026-12-29T12:00:00Z".to_string(),
            },
        ];

        for msg in &messages_to_server {
            let json = serde_json::to_string(msg).expect("serialize AgentToServer");
            let value: serde_json::Value = serde_json::from_str(&json).expect("parse Value");
            assert!(value.get("type").is_some(), "type tag eksik: {json}");
            let decoded: AgentToServer =
                serde_json::from_str(&json).expect("deserialize AgentToServer");
            assert_eq!(msg, &decoded);
        }

        let messages_to_agent = vec![
            ServerToAgent::Registered {
                server_time: "2026-12-29T12:00:00Z".to_string(),
            },
            ServerToAgent::ShowAnnouncement {
                announcement_id: "ann-1".to_string(),
                body: "Öğretmenler odasında toplantı var.".to_string(),
                reply_type: ReplyType::FreeText,
                important: true,
                quick_replies: vec!["Tamam".to_string(), "Geliyorum".to_string()],
                timeout_secs: TIMEOUT_REPLY_SECS,
            },
            ServerToAgent::Ping,
        ];

        for msg in &messages_to_agent {
            let json = serde_json::to_string(msg).expect("serialize ServerToAgent");
            let value: serde_json::Value = serde_json::from_str(&json).expect("parse Value");
            assert!(value.get("type").is_some(), "type tag eksik: {json}");
            let decoded: ServerToAgent =
                serde_json::from_str(&json).expect("deserialize ServerToAgent");
            assert_eq!(msg, &decoded);
        }
    }

    #[test]
    fn test_ui_event_json_roundtrip() {
        let events = vec![
            UiEvent::BoardUpdated(BoardSummary {
                id: "board-1".to_string(),
                name: "9-B".to_string(),
                hostname: "etap-9b".to_string(),
                ip: "192.168.1.25".to_string(),
                active_user: Some("ayse".to_string()),
                is_locked: false,
                online: true,
                agent_version: "0.1.2".to_string(),
                group_id: Some("grp-1".to_string()),
                group_name: Some("1. Kat".to_string()),
                group_color: Some("#2563eb".to_string()),
                mac_address: None,
                broadcast_ip: None,
                subnet_cidr: None,
                last_seen_at: "2026-12-29T12:00:00Z".to_string(),
                created_at: "2026-12-29T08:00:00Z".to_string(),
            }),
            UiEvent::AnnouncementCreated(AnnouncementSummary {
                id: "ann-1".to_string(),
                body: "Tören bahçede yapılacak.".to_string(),
                reply_type: ReplyType::AckOnly,
                important: false,
                quick_replies: vec![],
                timeout_secs: 30,
                created_by: "admin".to_string(),
                created_at: "2026-12-29T12:00:00Z".to_string(),
            }),
            UiEvent::DeliveryUpdated(DeliveryRecord {
                announcement_id: "ann-1".to_string(),
                board_id: "board-1".to_string(),
                board_name_snapshot: "9-B".to_string(),
                teacher_name: Some("Ayşe Demir".to_string()),
                status: DeliveryStatus::Read,
                reply_text: None,
                sent_at: "2026-12-29T12:00:00Z".to_string(),
                updated_at: "2026-12-29T12:00:10Z".to_string(),
            }),
        ];

        for event in &events {
            let json = serde_json::to_string(event).expect("serialize UiEvent");
            let value: serde_json::Value = serde_json::from_str(&json).expect("parse Value");
            assert!(value.get("type").is_some(), "type tag eksik: {json}");
            let decoded: UiEvent = serde_json::from_str(&json).expect("deserialize UiEvent");
            assert_eq!(event, &decoded);
        }
    }

    #[test]
    fn test_semver_is_newer() {
        assert!(semver_is_newer("0.1.0", "0.1.1"));
        assert!(semver_is_newer("0.1.0", "v0.2.0"));
        assert!(semver_is_newer("0.9.9", "1.0.0"));
        assert!(!semver_is_newer("0.1.0", "0.1.0"));
        assert!(!semver_is_newer("0.2.0", "0.1.9"));
        assert!(!semver_is_newer("0.1.0", "invalid"));
    }

    #[test]
    fn test_popup_io_json_roundtrip() {
        let input = PopupInput {
            announcement_id: "ann-42".to_string(),
            body: "Nöbet değişimi hakkında".to_string(),
            reply_type: ReplyType::YesNo,
            important: true,
            quick_replies: vec![],
            timeout_secs: 300,
            audio_player: None,
        };
        let input_json = serde_json::to_string(&input).expect("serialize PopupInput");
        let decoded_input: PopupInput =
            serde_json::from_str(&input_json).expect("deserialize PopupInput");
        assert_eq!(input, decoded_input);

        let output = PopupOutput {
            status: DeliveryStatus::Replied,
            reply_text: Some("Evet".to_string()),
        };
        let output_json = serde_json::to_string(&output).expect("serialize PopupOutput");
        let decoded_output: PopupOutput =
            serde_json::from_str(&output_json).expect("deserialize PopupOutput");
        assert_eq!(output, decoded_output);
    }

    #[test]
    fn test_reply_type_timeouts_and_string_conversion() {
        assert_eq!(ReplyType::AckOnly.default_timeout_secs(), 30);
        assert_eq!(ReplyType::YesNo.default_timeout_secs(), 300);
        assert_eq!(ReplyType::FreeText.default_timeout_secs(), 300);

        for rt in [ReplyType::AckOnly, ReplyType::YesNo, ReplyType::FreeText] {
            let s = rt.as_str();
            let parsed = ReplyType::from_str(s).expect("parse ReplyType");
            assert_eq!(rt, parsed);
        }
        assert!(ReplyType::from_str("Unknown").is_err());
    }

    #[test]
    fn test_delivery_status_labels_and_string_conversion() {
        let statuses = [
            DeliveryStatus::Pending,
            DeliveryStatus::Unreachable,
            DeliveryStatus::NoActiveSession,
            DeliveryStatus::ScreenLocked,
            DeliveryStatus::Read,
            DeliveryStatus::Replied,
            DeliveryStatus::Dismissed,
            DeliveryStatus::TimedOut,
        ];

        for status in statuses {
            assert!(!status.label_tr().is_empty());
            let parsed = DeliveryStatus::from_str(status.as_str()).expect("parse DeliveryStatus");
            assert_eq!(status, parsed);
        }
        assert!(DeliveryStatus::from_str("InvalidStatus").is_err());
    }

    #[test]
    fn test_validate_announcement_body_unicode_and_limits() {
        assert_eq!(
            validate_announcement_body(""),
            Err(ProtocolError::EmptyAnnouncementBody)
        );
        assert_eq!(
            validate_announcement_body("   \n\t  "),
            Err(ProtocolError::EmptyAnnouncementBody)
        );

        assert_eq!(
            validate_announcement_body("  Duyuru metni  "),
            Ok("Duyuru metni".to_string())
        );

        let exact_limit = "ş".repeat(MAX_ANNOUNCEMENT_CHARS);
        assert_eq!(exact_limit.chars().count(), 1000);
        assert_eq!(validate_announcement_body(&exact_limit), Ok(exact_limit));

        let over_limit = "ş".repeat(MAX_ANNOUNCEMENT_CHARS + 1);
        assert_eq!(
            validate_announcement_body(&over_limit),
            Err(ProtocolError::AnnouncementTooLong {
                max: MAX_ANNOUNCEMENT_CHARS,
                actual: 1001,
            })
        );
    }

    #[test]
    fn test_validate_quick_replies_limits() {
        assert_eq!(validate_quick_replies(&[]), Ok(vec![]));

        let defaults: Vec<String> = DEFAULT_QUICK_REPLIES
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(validate_quick_replies(&defaults), Ok(defaults.clone()));

        let valid_six: Vec<String> = (0..MAX_QUICK_REPLIES)
            .map(|_| format!("  {}  ", "ğ".repeat(MAX_QUICK_REPLY_CHARS)))
            .collect();
        let expected_six: Vec<String> = (0..MAX_QUICK_REPLIES)
            .map(|_| "ğ".repeat(MAX_QUICK_REPLY_CHARS))
            .collect();
        assert_eq!(validate_quick_replies(&valid_six), Ok(expected_six));

        let seven: Vec<String> = (0..=MAX_QUICK_REPLIES)
            .map(|i| format!("Cevap {i}"))
            .collect();
        assert_eq!(
            validate_quick_replies(&seven),
            Err(ProtocolError::TooManyQuickReplies {
                max: MAX_QUICK_REPLIES,
                actual: 7,
            })
        );

        let too_long = vec!["ğ".repeat(MAX_QUICK_REPLY_CHARS + 1)];
        assert_eq!(
            validate_quick_replies(&too_long),
            Err(ProtocolError::QuickReplyTooLong {
                max: MAX_QUICK_REPLY_CHARS,
                actual: 41,
            })
        );

        let with_empty = vec!["Tamam".to_string(), "   ".to_string()];
        assert_eq!(
            validate_quick_replies(&with_empty),
            Err(ProtocolError::EmptyQuickReply)
        );
    }

    #[test]
    fn test_voice_protocol_json_roundtrip() {
        let start = ServerToAgent::VoiceStart {
            session_id: "vs-1".to_string(),
            sample_rate: 16_000,
            channels: 1,
            chime: true,
            playback_mode: AudioPlaybackMode::Player,
            title: Some("Canlı Anons — admin".to_string()),
        };
        let start_json = serde_json::to_string(&start).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerToAgent>(&start_json).unwrap(),
            start
        );

        let stop = ServerToAgent::VoiceStop {
            session_id: "vs-1".to_string(),
        };
        let stop_json = serde_json::to_string(&stop).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerToAgent>(&stop_json).unwrap(),
            stop
        );

        let ui_evt = UiEvent::VoiceStateChanged(VoiceState {
            active: true,
            session_id: Some("vs-1".to_string()),
            started_by: Some("admin".to_string()),
            board_ids: vec!["b1".to_string(), "b2".to_string()],
            started_at: Some("2026-12-30T08:00:00Z".to_string()),
        });
        let ui_json = serde_json::to_string(&ui_evt).unwrap();
        assert_eq!(
            serde_json::from_str::<UiEvent>(&ui_json).unwrap(),
            ui_evt
        );

        let ctrl: VoiceClientControl =
            serde_json::from_str(r#"{"type":"Start","board_ids":["b1"]}"#).unwrap();
        assert_eq!(
            ctrl,
            VoiceClientControl::Start {
                board_ids: vec!["b1".to_string()],
                sample_rate: 16_000,
                chime: true,
                playback_mode: AudioPlaybackMode::AutoPlay,
            }
        );

        let ctrl_player: VoiceClientControl = serde_json::from_str(
            r#"{"type":"Start","board_ids":["b1"],"playback_mode":"player"}"#,
        )
        .unwrap();
        assert_eq!(
            ctrl_player,
            VoiceClientControl::Start {
                board_ids: vec!["b1".to_string()],
                sample_rate: 16_000,
                chime: true,
                playback_mode: AudioPlaybackMode::Player,
            }
        );

        let clip = ServerToAgent::PlayAudioClip {
            clip_id: "clip-1".to_string(),
            download_path: "/api/agent/clips/clip-1".to_string(),
            sha256: "abc123".to_string(),
            chime: true,
            playback_mode: AudioPlaybackMode::Player,
            title: Some("Teneffüs Duyurusu".to_string()),
        };
        let clip_json = serde_json::to_string(&clip).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerToAgent>(&clip_json).unwrap(),
            clip
        );

        // Eski istemci uyumluluğu: playback_mode ve title olmadan ayrıştırma
        let legacy_clip: ServerToAgent = serde_json::from_str(
            r#"{"type":"PlayAudioClip","clip_id":"c1","download_path":"/p","sha256":"h","chime":true}"#,
        )
        .unwrap();
        assert_eq!(
            legacy_clip,
            ServerToAgent::PlayAudioClip {
                clip_id: "c1".to_string(),
                download_path: "/p".to_string(),
                sha256: "h".to_string(),
                chime: true,
                playback_mode: AudioPlaybackMode::AutoPlay,
                title: None,
            }
        );

        let save = ServerToAgent::SaveDesktopFile {
            transfer_id: "ft-1".to_string(),
            file_name: "ders-programi.pdf".to_string(),
            download_path: "/api/agent/files/ft-1".to_string(),
            sha256: "def456".to_string(),
            overwrite: true,
        };
        let save_json = serde_json::to_string(&save).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerToAgent>(&save_json).unwrap(),
            save
        );

        let ft_res = AgentToServer::FileTransferResult {
            transfer_id: "ft-1".to_string(),
            ok: true,
            saved_path: Some("/home/ogretmen/Masaüstü/ders-programi.pdf".to_string()),
            error: None,
        };
        let ft_json = serde_json::to_string(&ft_res).unwrap();
        assert_eq!(
            serde_json::from_str::<AgentToServer>(&ft_json).unwrap(),
            ft_res
        );
    }

    #[test]
    fn test_signage_protocol_helpers_and_roundtrip() {
        assert_eq!(parse_hhmm_to_minutes("08:30"), Some(510));
        assert_eq!(parse_hhmm_to_minutes("23:59"), Some(1439));
        assert_eq!(parse_hhmm_to_minutes("24:00"), None);
        assert_eq!(parse_hhmm_to_minutes("8:30"), None);
        assert!(SIGNAGE_PLAYER_HTML.contains("Teneffüs Panosu"));

        assert!(target_matches_board(&TargetType::All, None, "b1", None));
        assert!(target_matches_board(
            &TargetType::Group,
            Some("g1"),
            "b1",
            Some("g1")
        ));
        assert!(!target_matches_board(
            &TargetType::Group,
            Some("g1"),
            "b1",
            Some("g2")
        ));
        assert!(target_matches_board(
            &TargetType::Board,
            Some("b1"),
            "b1",
            None
        ));

        let cfg = BoardSignageConfig {
            server_time_utc: "2026-12-30T10:00:00Z".to_string(),
            server_tz_offset_secs: 10800,
            settings: SignageSettings::default(),
            lockscreen_posters: vec![],
            break_schedules: vec![BreakScheduleSlot {
                id: "s1".to_string(),
                label: "1. Teneffüs".to_string(),
                days_mask: 31,
                start_time: "09:10".to_string(),
                end_time: "09:20".to_string(),
                target_type: TargetType::All,
                target_id: None,
                enabled: true,
                created_at: "2026-12-30T08:00:00Z".to_string(),
            }],
            break_media: vec![],
            tickers: vec![],
            manual_override: None,
        };

        let sync = ServerToAgent::SignageSync(Box::new(cfg));
        let json = serde_json::to_string(&sync).unwrap();
        assert_eq!(serde_json::from_str::<ServerToAgent>(&json).unwrap(), sync);
    }

    #[test]
    fn test_normalize_mac_address_and_magic_packet() {
        assert_eq!(
            normalize_mac_address("aa-bb-cc-dd-ee-ff").unwrap(),
            "AA:BB:CC:DD:EE:FF"
        );
        assert_eq!(
            normalize_mac_address("00:11:22:33:44:55").unwrap(),
            "00:11:22:33:44:55"
        );
        assert_eq!(
            normalize_mac_address("aabbccddeeff").unwrap(),
            "AA:BB:CC:DD:EE:FF"
        );
        assert!(normalize_mac_address("GG:11:22:33:44:55").is_err());
        assert!(normalize_mac_address("AA:BB:CC").is_err());

        let pkt = build_wol_magic_packet("01:23:45:67:89:AB").unwrap();
        assert_eq!(pkt.len(), 102);
        assert_eq!(&pkt[0..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(
                &pkt[6 + i * 6..12 + i * 6],
                &[0x01, 0x23, 0x45, 0x67, 0x89, 0xAB]
            );
        }
    }

    #[test]
    fn test_legacy_register_deserializes_without_network_fields() {
        let legacy_json = r#"{"type":"Register","board_id":"b1","board_name":"10-A","hostname":"h1","active_user":null,"is_locked":false,"agent_version":"0.5.4"}"#;
        let decoded: AgentToServer = serde_json::from_str(legacy_json).unwrap();
        match decoded {
            AgentToServer::Register {
                mac_address,
                broadcast_ip,
                subnet_cidr,
                ..
            } => {
                assert_eq!(mac_address, None);
                assert_eq!(broadcast_ip, None);
                assert_eq!(subnet_cidr, None);
            }
            other => panic!("Beklenmeyen varyant: {other:?}"),
        }
    }

    #[test]
    fn test_device_control_wol_vnc_messages_roundtrip() {
        let msgs = vec![
            ServerToAgent::DeviceControl {
                command_id: "cmd-1".into(),
                action: DeviceControlAction::Shutdown,
                delay_secs: 30,
                message: Some("Tahta kapanıyor".into()),
            },
            ServerToAgent::SendWol {
                request_id: "req-1".into(),
                target_board_id: "b2".into(),
                mac_address: "AA:BB:CC:DD:EE:FF".into(),
                broadcast_ip: Some("10.10.20.255".into()),
            },
            ServerToAgent::StartVnc {
                session_id: "vnc-1".into(),
                view_only: false,
            },
            ServerToAgent::StopVnc {
                session_id: "vnc-1".into(),
            },
        ];
        for msg in msgs {
            let json = serde_json::to_string(&msg).unwrap();
            let back: ServerToAgent = serde_json::from_str(&json).unwrap();
            assert_eq!(msg, back);
        }
    }

    #[test]
    fn test_discovery_messages_roundtrip() {
        let req = DiscoveryRequest {
            magic: DISCOVERY_REQ_MAGIC.to_string(),
            nonce: "abc123".to_string(),
        };
        let req_json = serde_json::to_string(&req).unwrap();
        assert_eq!(
            serde_json::from_str::<DiscoveryRequest>(&req_json).unwrap(),
            req
        );

        let resp = DiscoveryResponse {
            magic: DISCOVERY_RESP_MAGIC.to_string(),
            nonce: "abc123".to_string(),
            ws_port: 8080,
            ws_path: "/ws/agent".to_string(),
            use_tls: false,
            token_proof: "deadbeef".to_string(),
        };
        let resp_json = serde_json::to_string(&resp).unwrap();
        assert_eq!(
            serde_json::from_str::<DiscoveryResponse>(&resp_json).unwrap(),
            resp
        );
        assert_eq!(
            discovery_proof_payload("abc123", "tok"),
            "etap-mys-discovery:abc123:tok"
        );
    }
}
