//! Sunucudan ses kaydı (WAV) indirip çalma ve tahta Masaüstü klasörüne dosya kaydetme modülü.

use crate::popup_runner::{PopupRunner, ProcessPopupRunner};
use crate::session::SessionInfo;
use crate::updater::{sha256_hex, ws_url_to_http_base};
use crate::voice_player::VoicePlayer;
use protocol::{
    AgentToServer, AudioPlaybackMode, AudioPlayerKind, AudioPlayerSpec, PopupInput, ReplyType,
};
use std::path::{Path, PathBuf};
use tracing::{info, warn};

/// Minimal WAV (PCM16 LE) ayrıştırıcı: `(sample_rate, channels, pcm_data_slice)` döndürür.
pub fn parse_wav_pcm16(bytes: &[u8]) -> Result<(u32, u16, &[u8]), String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Geçersiz WAV başlığı".to_string());
    }

    let mut offset = 12usize;
    let mut sample_rate: Option<u32> = None;
    let mut channels: Option<u16> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut audio_format: Option<u16> = None;
    let mut data_slice: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let data_start = offset + 8;
        let data_end = data_start.saturating_add(chunk_size).min(bytes.len());

        if chunk_id == b"fmt " && data_end - data_start >= 16 {
            audio_format = Some(u16::from_le_bytes([
                bytes[data_start],
                bytes[data_start + 1],
            ]));
            channels = Some(u16::from_le_bytes([
                bytes[data_start + 2],
                bytes[data_start + 3],
            ]));
            sample_rate = Some(u32::from_le_bytes([
                bytes[data_start + 4],
                bytes[data_start + 5],
                bytes[data_start + 6],
                bytes[data_start + 7],
            ]));
            bits_per_sample = Some(u16::from_le_bytes([
                bytes[data_start + 14],
                bytes[data_start + 15],
            ]));
        } else if chunk_id == b"data" {
            data_slice = Some(&bytes[data_start..data_end]);
        }

        let padded = chunk_size + (chunk_size % 2);
        offset = data_start.saturating_add(padded);
    }

    if audio_format != Some(1) {
        return Err("Yalnızca sıkıştırılmamış PCM WAV desteklenir".to_string());
    }
    if bits_per_sample != Some(16) {
        return Err("Yalnızca 16-bit PCM WAV desteklenir".to_string());
    }
    let sr = sample_rate.ok_or_else(|| "WAV örnekleme hızı eksik".to_string())?;
    let ch = channels.ok_or_else(|| "WAV kanal sayısı eksik".to_string())?;
    let pcm = data_slice.ok_or_else(|| "WAV veri bölümü eksik".to_string())?;
    Ok((sr, ch, pcm))
}

async fn download_from_server(
    server_ws_url: &str,
    token: &str,
    download_path: &str,
    expected_sha256: &str,
) -> Result<Vec<u8>, String> {
    let base = ws_url_to_http_base(server_ws_url)
        .ok_or_else(|| "Sunucu HTTP adresi çözülemedi".to_string())?;
    let url = format!("{base}{download_path}");

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| format!("HTTP istemcisi oluşturulamadı: {e}"))?;

    let resp = client
        .get(&url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("Sunucudan dosya indirilemedi: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Sunucu hata kodu döndürdü (HTTP {})", resp.status()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("İndirilen veri okunamadı: {e}"))?
        .to_vec();

    let expected = expected_sha256.trim().to_ascii_lowercase();
    if !expected.is_empty() {
        let actual = sha256_hex(&bytes);
        if actual != expected {
            return Err("SHA-256 doğrulama hatası".to_string());
        }
    }

    Ok(bytes)
}

/// Sunucudan WAV ses kaydını indirir; `AutoPlay` modunda arka planda çalar,
/// `Player` modunda tahta ekranında etkileşimli ses oynatıcı penceresini açar.
#[allow(clippy::too_many_arguments)]
pub async fn download_and_play_audio_clip(
    server_ws_url: String,
    token: String,
    clip_id: String,
    download_path: String,
    sha256: String,
    chime: bool,
    playback_mode: AudioPlaybackMode,
    title: Option<String>,
    popup_bin: PathBuf,
    voice_player: VoicePlayer,
    session: SessionInfo,
) {
    match download_from_server(&server_ws_url, &token, &download_path, &sha256).await {
        Ok(bytes) => match parse_wav_pcm16(&bytes) {
            Ok((sample_rate, channels, pcm_slice)) => {
                if playback_mode == AudioPlaybackMode::Player {
                    let safe_id: String = clip_id
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                        .collect();
                    let tmp_path = std::env::temp_dir()
                        .join(format!("etap-mys-clip-{safe_id}.wav"));
                    if let Err(err) = tokio::fs::write(&tmp_path, &bytes).await {
                        warn!(%clip_id, "Geçici WAV dosyası yazılamadı: {err}");
                        return;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = std::fs::set_permissions(
                            &tmp_path,
                            std::fs::Permissions::from_mode(0o644),
                        );
                    }
                    let display_title = title
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| "Sesli Mesaj".to_string());
                    info!(
                        %clip_id,
                        path = %tmp_path.display(),
                        "Ses kaydı indirildi, tahtada oynatıcı penceresi açılıyor"
                    );
                    let input = PopupInput {
                        announcement_id: clip_id.clone(),
                        body: String::new(),
                        reply_type: ReplyType::AckOnly,
                        important: false,
                        quick_replies: Vec::new(),
                        timeout_secs: 0,
                        audio_player: Some(AudioPlayerSpec {
                            title: display_title,
                            subtitle: Some("Dinlemek için Oynat düğmesine dokunun.".to_string()),
                            mode: AudioPlayerKind::Clip {
                                wav_path: tmp_path.to_string_lossy().to_string(),
                                chime,
                            },
                        }),
                    };
                    let runner = ProcessPopupRunner::new(popup_bin);
                    let _ = runner.run(input, session).await;
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    return;
                }

                info!(
                    %clip_id,
                    sample_rate,
                    channels,
                    pcm_bytes = pcm_slice.len(),
                    "Ses kaydı indirildi, oynatılıyor"
                );
                voice_player.play_pcm_clip(
                    clip_id,
                    sample_rate,
                    channels,
                    chime,
                    pcm_slice.to_vec(),
                    &session,
                );
            }
            Err(err) => {
                warn!(%clip_id, "WAV ses kaydı ayrıştırılamadı: {err}");
            }
        },
        Err(err) => {
            warn!(%clip_id, "Ses kaydı indirilemedi: {err}");
        }
    }
}

/// `~/.config/user-dirs.dirs` içeriğinden `XDG_DESKTOP_DIR` değerini çözer.
pub fn parse_xdg_desktop_dir(content: &str, home_dir: &str) -> Option<PathBuf> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("XDG_DESKTOP_DIR=") {
            let unquoted = rest.trim().trim_matches('"').trim_matches('\'');
            if unquoted.is_empty() {
                continue;
            }
            if let Some(rel) = unquoted.strip_prefix("$HOME/") {
                return Some(Path::new(home_dir).join(rel));
            }
            if unquoted == "$HOME" {
                return Some(PathBuf::from(home_dir));
            }
            return Some(PathBuf::from(unquoted));
        }
    }
    None
}

/// Platforma ve aktif oturuma göre kullanıcının Masaüstü klasörünü belirler.
pub fn resolve_desktop_dir(session: &SessionInfo) -> Result<PathBuf, String> {
    #[cfg(target_os = "windows")]
    {
        let home = session
            .home_dir
            .clone()
            .or_else(|| std::env::var("USERPROFILE").ok())
            .ok_or_else(|| "Kullanıcı profil dizini (USERPROFILE) bulunamadı".to_string())?;
        let onedrive_desktop = Path::new(&home).join("OneDrive").join("Desktop");
        if onedrive_desktop.is_dir() {
            return Ok(onedrive_desktop);
        }
        let desktop = Path::new(&home).join("Desktop");
        return Ok(desktop);
    }

    #[cfg(target_os = "linux")]
    {
        let home = session
            .home_dir
            .as_deref()
            .ok_or_else(|| "Aktif kullanıcı oturumu yok".to_string())?;

        let user_dirs_path = Path::new(home).join(".config").join("user-dirs.dirs");
        if let Ok(content) = std::fs::read_to_string(&user_dirs_path) {
            if let Some(parsed) = parse_xdg_desktop_dir(&content, home) {
                return Ok(parsed);
            }
        }

        let tr_desktop = Path::new(home).join("Masaüstü");
        if tr_desktop.is_dir() {
            return Ok(tr_desktop);
        }
        let en_desktop = Path::new(home).join("Desktop");
        if en_desktop.is_dir() {
            return Ok(en_desktop);
        }
        return Ok(tr_desktop);
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let home = session
            .home_dir
            .clone()
            .or_else(|| std::env::var("HOME").ok())
            .ok_or_else(|| "Kullanıcı ev dizini bulunamadı".to_string())?;
        Ok(Path::new(&home).join("Desktop"))
    }
}

/// `overwrite == false` olduğunda çakışmayan benzersiz dosya yolu seçer (`dosya (1).pdf` vb.).
pub fn choose_destination_path(desktop_dir: &Path, file_name: &str, overwrite: bool) -> PathBuf {
    let base = Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("dosya");
    let direct = desktop_dir.join(base);
    if overwrite || !direct.exists() {
        return direct;
    }

    let stem = Path::new(base)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(base);
    let ext = Path::new(base).extension().and_then(|e| e.to_str());

    for idx in 1..=999 {
        let candidate_name = match ext {
            Some(ext) => format!("{stem} ({idx}).{ext}"),
            None => format!("{stem} ({idx})"),
        };
        let candidate = desktop_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    direct
}

/// Sunucudan dosyayı indirir, SHA-256 doğrular, Masaüstüne kaydeder ve sonucu döndürür.
#[allow(clippy::too_many_arguments)]
pub async fn download_and_save_desktop_file(
    server_ws_url: String,
    token: String,
    transfer_id: String,
    file_name: String,
    download_path: String,
    sha256: String,
    overwrite: bool,
    session: SessionInfo,
) -> AgentToServer {
    let desktop_dir = match resolve_desktop_dir(&session) {
        Ok(dir) => dir,
        Err(err) => {
            warn!(%transfer_id, "Masaüstü dizini belirlenemedi: {err}");
            return AgentToServer::FileTransferResult {
                transfer_id,
                ok: false,
                saved_path: None,
                error: Some(err),
            };
        }
    };

    let bytes = match download_from_server(&server_ws_url, &token, &download_path, &sha256).await {
        Ok(b) => b,
        Err(err) => {
            warn!(%transfer_id, "Dosya indirilemedi: {err}");
            return AgentToServer::FileTransferResult {
                transfer_id,
                ok: false,
                saved_path: None,
                error: Some(err),
            };
        }
    };

    if let Err(err) = tokio::fs::create_dir_all(&desktop_dir).await {
        return AgentToServer::FileTransferResult {
            transfer_id,
            ok: false,
            saved_path: None,
            error: Some(format!("Masaüstü dizini oluşturulamadı: {err}")),
        };
    }

    let dest = choose_destination_path(&desktop_dir, &file_name, overwrite);
    if let Err(err) = tokio::fs::write(&dest, &bytes).await {
        return AgentToServer::FileTransferResult {
            transfer_id,
            ok: false,
            saved_path: None,
            error: Some(format!("Dosya yazılamadı: {err}")),
        };
    }

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o644));
        if session.uid.is_some() || session.gid.is_some() {
            let _ = std::os::unix::fs::chown(&dest, session.uid, session.gid);
        }
    }

    let saved = dest.to_string_lossy().to_string();
    info!(%transfer_id, path = %saved, bytes = bytes.len(), "Dosya masaüstüne kaydedildi");

    AgentToServer::FileTransferResult {
        transfer_id,
        ok: true,
        saved_path: Some(saved),
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_xdg_desktop_dir() {
        let sample = r#"
# Yorum satırı
XDG_DESKTOP_DIR="$HOME/Masaüstü"
XDG_DOCUMENTS_DIR="$HOME/Belgeler"
"#;
        assert_eq!(
            parse_xdg_desktop_dir(sample, "/home/ogretmen"),
            Some(PathBuf::from("/home/ogretmen/Masaüstü"))
        );
    }

    #[test]
    fn test_parse_wav_pcm16_valid() {
        let mut wav = Vec::new();
        let pcm = [0u8, 1, 2, 3];
        let total_size = (36 + pcm.len()) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&total_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&16000u32.to_le_bytes()); // sample rate
        wav.extend_from_slice(&32000u32.to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);

        let (sr, ch, data) = parse_wav_pcm16(&wav).unwrap();
        assert_eq!(sr, 16000);
        assert_eq!(ch, 1);
        assert_eq!(data, &pcm);
    }
}
