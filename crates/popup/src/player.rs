//! Platform-bağımsız WAV (PCM16 LE) ses kaydı oynatıcı motoru (`rodio::Sink`).
//!
//! Tahtada "Tahtada Oynatıcı Göster" modunda gelen sesli mesajlar için
//! oynat, duraklat, baştan başlat ve süre/ilerleme takibi sağlar.

use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle, Sink};
use std::fs;
use std::time::Instant;

/// Ayrıştırılmış WAV PCM16 ses verisi.
#[derive(Debug, Clone)]
pub struct WavClipData {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
    pub duration_secs: f32,
}

/// Standart RIFF/WAVE PCM16 LE dosyasını `f32` örneklere dönüştürür.
pub fn parse_wav_pcm16(bytes: &[u8]) -> Result<WavClipData, String> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Geçersiz WAV dosya başlığı".to_string());
    }

    let mut pos = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: Option<u16> = None;
    let mut sample_rate: Option<u32> = None;
    let mut bits_per_sample: Option<u16> = None;
    let mut pcm_bytes: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;

        let end = pos.saturating_add(chunk_size).min(bytes.len());
        let data = &bytes[pos..end];

        if chunk_id == b"fmt " && data.len() >= 16 {
            audio_format = Some(u16::from_le_bytes([data[0], data[1]]));
            channels = Some(u16::from_le_bytes([data[2], data[3]]));
            sample_rate = Some(u32::from_le_bytes([data[4], data[5], data[6], data[7]]));
            bits_per_sample = Some(u16::from_le_bytes([data[14], data[15]]));
        } else if chunk_id == b"data" {
            pcm_bytes = Some(data);
        }

        pos = end + (chunk_size % 2);
    }

    if audio_format != Some(1) || bits_per_sample != Some(16) {
        return Err("Yalnızca PCM16 LE WAV formatı desteklenir".to_string());
    }
    let ch = channels.filter(|&c| c == 1 || c == 2).ok_or("Geçersiz kanal sayısı")?;
    let sr = sample_rate
        .filter(|&r| (8_000..=96_000).contains(&r))
        .ok_or("Geçersiz örnekleme hızı")?;
    let raw = pcm_bytes.ok_or("WAV data bloğu bulunamadı")?;

    let mut samples = Vec::with_capacity(raw.len() / 2);
    for pair in raw.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]);
        samples.push(s as f32 / 32768.0);
    }
    let total_frames = samples.len() as f32 / ch as f32;
    let duration_secs = (total_frames / sr as f32).max(0.0);

    Ok(WavClipData {
        sample_rate: sr,
        channels: ch,
        samples,
        duration_secs,
    })
}

/// Saniye değerini `MM:SS` biçiminde biçimlendirir.
pub fn format_mmss(secs: f32) -> String {
    let total = secs.max(0.0).floor() as u32;
    let m = total / 60;
    let s = total % 60;
    format!("{m:02}:{s:02}")
}

/// Etkileşimli WAV ses klibi oynatıcısı.
pub struct ClipPlayer {
    clip: WavClipData,
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sink: Option<Sink>,
    playing: bool,
    accumulated_secs: f32,
    play_started_at: Option<Instant>,
    audio_error: Option<String>,
}

impl ClipPlayer {
    /// Diskteki WAV dosyasından yeni oynatıcı oluşturur (başlangıçta duraklatılmış/hazır bekler).
    pub fn from_file(path: &str) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("Ses dosyası okunamadı: {e}"))?;
        let clip = parse_wav_pcm16(&bytes)?;
        let (stream, handle, audio_error) = match OutputStream::try_default() {
            Ok((s, h)) => (Some(s), Some(h), None),
            Err(e) => (None, None, Some(format!("Ses çıkışı bulunamadı: {e}"))),
        };
        Ok(Self {
            clip,
            _stream: stream,
            handle,
            sink: None,
            playing: false,
            accumulated_secs: 0.0,
            play_started_at: None,
            audio_error,
        })
    }

    /// Oynatıcının toplam ses süresi (saniye).
    pub fn duration_secs(&self) -> f32 {
        self.clip.duration_secs
    }

    /// Ses donanımı hatası varsa döner.
    #[allow(dead_code)]
    pub fn audio_error(&self) -> Option<&str> {
        self.audio_error.as_deref()
    }

    /// Şu an oynatılıyor mu?
    pub fn is_playing(&mut self) -> bool {
        self.refresh_finished_state();
        self.playing
    }

    /// Geçen oynatma süresi (saniye).
    pub fn elapsed_secs(&mut self) -> f32 {
        self.refresh_finished_state();
        let current = self.accumulated_secs
            + self
                .play_started_at
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
        current.clamp(0.0, self.clip.duration_secs)
    }

    /// İlerleme oranı `[0.0, 1.0]`.
    pub fn progress(&mut self) -> f32 {
        if self.clip.duration_secs <= 0.001 {
            return 0.0;
        }
        (self.elapsed_secs() / self.clip.duration_secs).clamp(0.0, 1.0)
    }

    /// Oynat / Duraklat geçişi yapar.
    pub fn toggle(&mut self) {
        self.refresh_finished_state();
        if self.playing {
            self.pause();
        } else {
            self.play();
        }
    }

    /// Oynatmayı başlatır veya duraklatıldığı yerden devam ettirir; bitmişse baştan çalar.
    pub fn play(&mut self) {
        self.refresh_finished_state();
        if self.playing {
            return;
        }

        if let Some(ref sink) = self.sink {
            if !sink.empty() {
                sink.play();
                self.playing = true;
                self.play_started_at = Some(Instant::now());
                return;
            }
        }

        self.start_from_beginning();
    }

    /// Oynatmayı duraklatır.
    pub fn pause(&mut self) {
        if !self.playing {
            return;
        }
        if let Some(ref sink) = self.sink {
            sink.pause();
        }
        if let Some(started) = self.play_started_at.take() {
            self.accumulated_secs =
                (self.accumulated_secs + started.elapsed().as_secs_f32()).min(self.clip.duration_secs);
        }
        self.playing = false;
    }

    /// Sesi baştan başlatır.
    pub fn restart(&mut self) {
        self.stop();
        self.start_from_beginning();
    }

    /// Oynatmayı tamamen durdurur ve konumu sıfırlar.
    pub fn stop(&mut self) {
        if let Some(sink) = self.sink.take() {
            sink.stop();
        }
        self.playing = false;
        self.accumulated_secs = 0.0;
        self.play_started_at = None;
    }

    fn start_from_beginning(&mut self) {
        self.accumulated_secs = 0.0;
        if let Some(ref handle) = self.handle {
            match Sink::try_new(handle) {
                Ok(sink) => {
                    let source = SamplesBuffer::new(
                        self.clip.channels,
                        self.clip.sample_rate,
                        self.clip.samples.clone(),
                    );
                    sink.append(source);
                    sink.play();
                    self.sink = Some(sink);
                    self.playing = true;
                    self.play_started_at = Some(Instant::now());
                }
                Err(e) => {
                    self.audio_error = Some(format!("Ses kanalı açılamadı: {e}"));
                    self.playing = false;
                }
            }
        } else {
            // Donanım yoksa bile zaman akışını simüle etmeyelim; hata zaten gösterilir.
            self.playing = false;
        }
    }

    fn refresh_finished_state(&mut self) {
        if !self.playing {
            return;
        }
        let finished_by_sink = self.sink.as_ref().map(|s| s.empty()).unwrap_or(true);
        let elapsed = self.accumulated_secs
            + self
                .play_started_at
                .map(|t| t.elapsed().as_secs_f32())
                .unwrap_or(0.0);
        if finished_by_sink || elapsed >= self.clip.duration_secs + 0.15 {
            self.playing = false;
            self.play_started_at = None;
            self.accumulated_secs = self.clip.duration_secs;
            self.sink = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_wav(sample_rate: u32, channels: u16, pcm_samples: &[i16]) -> Vec<u8> {
        let data_size = (pcm_samples.len() * 2) as u32;
        let byte_rate = sample_rate * channels as u32 * 2;
        let block_align = channels * 2;
        let riff_size = 36 + data_size;

        let mut buf = Vec::with_capacity(44 + data_size as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        for &s in pcm_samples {
            buf.extend_from_slice(&s.to_le_bytes());
        }
        buf
    }

    #[test]
    fn test_parse_wav_pcm16_valid_and_duration() {
        let samples = vec![0i16; 16_000]; // 1.0 saniye @ 16kHz mono
        let wav = build_test_wav(16_000, 1, &samples);
        let parsed = parse_wav_pcm16(&wav).expect("geçerli WAV ayrıştırılmalı");
        assert_eq!(parsed.sample_rate, 16_000);
        assert_eq!(parsed.channels, 1);
        assert_eq!(parsed.samples.len(), 16_000);
        assert!((parsed.duration_secs - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_parse_wav_pcm16_rejects_invalid_header() {
        assert!(parse_wav_pcm16(b"not a wav").is_err());
    }

    #[test]
    fn test_format_mmss() {
        assert_eq!(format_mmss(0.0), "00:00");
        assert_eq!(format_mmss(5.9), "00:05");
        assert_eq!(format_mmss(65.0), "01:05");
        assert_eq!(format_mmss(-3.0), "00:00");
    }
}
