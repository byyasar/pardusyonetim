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
    },
    VoiceStop {
        session_id: String,
    },
    PlayAudioClip {
        clip_id: String,
        download_path: String,
        sha256: String,
        chime: bool,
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
    Ping,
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
            }
        );

        let clip = ServerToAgent::PlayAudioClip {
            clip_id: "clip-1".to_string(),
            download_path: "/api/agent/clips/clip-1".to_string(),
            sha256: "abc123".to_string(),
            chime: true,
        };
        let clip_json = serde_json::to_string(&clip).unwrap();
        assert_eq!(
            serde_json::from_str::<ServerToAgent>(&clip_json).unwrap(),
            clip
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
}
