//! Canlı sesli anons (PCM16 LE) çalma motoru.
//!
//! - Windows: Doğrudan süreç içinde `rodio` (WASAPI) ile arka planda hoparlörden çalar.
//! - Linux (Pardus ETAP 23): Aktif veya kilitli kullanıcı oturumu varsa kullanıcının
//!   `uid/gid` + `XDG_RUNTIME_DIR`/`PULSE_SERVER` ortamıyla `--audio-player` alt sürecinde,
//!   oturum yoksa doğrudan ALSA üzerinden çalar.

use crate::session::SessionInfo;
use rodio::{OutputStream, Sink, Source};
use std::io::Read;
#[cfg(target_os = "linux")]
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Jitter buffer kanal kapasitesi (paket başına ~40 ms → ~480 ms maksimum tampon).
const MAX_QUEUED_CHUNKS: usize = 12;
/// Ağ kesilmesinde takılı kalmayı önlemek için sessizlik zaman aşımı.
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(3);

/// PCM16 LE bayt dizisini `[-1.0, 1.0]` aralığında `f32` örneklere dönüştürür.
#[allow(clippy::chunks_exact_to_as_chunks)]
pub fn pcm16_le_to_f32(bytes: &[u8]) -> Vec<f32> {
    let sample_count = bytes.len() / 2;
    let mut out = Vec::with_capacity(sample_count);
    for pair in bytes.chunks_exact(2) {
        let sample = i16::from_le_bytes([pair[0], pair[1]]);
        out.push(sample as f32 / 32768.0);
    }
    out
}

/// Anons öncesi yumuşak iki notalı okul anons zili (Ding-Dong) örnekleri üretir.
pub fn generate_chime_samples(sample_rate: u32) -> Vec<f32> {
    let sr = sample_rate.max(8_000) as f32;
    let mut out = Vec::new();

    let push_tone = |buf: &mut Vec<f32>, freq: f32, ms: u32, amp: f32| {
        let total = ((sr * ms as f32) / 1000.0) as usize;
        let fade = ((sr * 0.015) as usize).max(1);
        for i in 0..total {
            let t = i as f32 / sr;
            let env = if i < fade {
                i as f32 / fade as f32
            } else if i + fade > total {
                (total - i) as f32 / fade as f32
            } else {
                1.0
            };
            let val = (2.0 * std::f32::consts::PI * freq * t).sin() * amp * env;
            buf.push(val);
        }
    };

    // Yumuşak E5 (659.25 Hz) -> kısa durak -> A5 (880 Hz)
    push_tone(&mut out, 659.25, 180, 0.24);
    out.resize(out.len() + ((sr * 0.05) as usize), 0.0);
    push_tone(&mut out, 880.0, 260, 0.26);
    out.resize(out.len() + ((sr * 0.06) as usize), 0.0);
    out
}

/// Kanal üzerinden gelen canlı `f32` PCM paketlerini `rodio::Source` olarak sunan akış kaynağı.
pub struct PcmStreamSource {
    rx: Receiver<Vec<f32>>,
    stop_flag: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
    current: Vec<f32>,
    pos: usize,
    last_audio_at: Instant,
}

impl PcmStreamSource {
    pub fn new(
        rx: Receiver<Vec<f32>>,
        stop_flag: Arc<AtomicBool>,
        sample_rate: u32,
        channels: u16,
        chime: bool,
    ) -> Self {
        let initial = if chime {
            generate_chime_samples(sample_rate)
        } else {
            Vec::new()
        };
        Self {
            rx,
            stop_flag,
            sample_rate: sample_rate.clamp(8_000, 48_000),
            channels: channels.clamp(1, 2),
            current: initial,
            pos: 0,
            last_audio_at: Instant::now(),
        }
    }
}

impl Iterator for PcmStreamSource {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stop_flag.load(Ordering::Relaxed) {
            return None;
        }

        if self.pos < self.current.len() {
            let s = self.current[self.pos];
            self.pos += 1;
            return Some(s);
        }

        match self.rx.recv_timeout(Duration::from_millis(50)) {
            Ok(mut next_chunk) => {
                // Birikmiş paketler varsa en sonuna atla (düşük gecikme koruması)
                let mut drained = 0;
                while let Ok(newer) = self.rx.try_recv() {
                    next_chunk = newer;
                    drained += 1;
                    if drained >= 4 {
                        break;
                    }
                }
                self.last_audio_at = Instant::now();
                if next_chunk.is_empty() {
                    return Some(0.0);
                }
                self.current = next_chunk;
                self.pos = 1;
                Some(self.current[0])
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if self.last_audio_at.elapsed() >= STREAM_IDLE_TIMEOUT {
                    None
                } else {
                    Some(0.0)
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Source for PcmStreamSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Kanal üzerinden gelen canlı ses paketlerini `rodio` ile bloklayarak çalar.
fn play_stream_blocking(
    rx: Receiver<Vec<f32>>,
    stop_flag: Arc<AtomicBool>,
    sample_rate: u32,
    channels: u16,
    chime: bool,
) -> Result<(), String> {
    let (_stream, stream_handle) =
        OutputStream::try_default().map_err(|e| format!("Ses çıkış cihazı açılamadı: {e}"))?;
    let sink = Sink::try_new(&stream_handle).map_err(|e| format!("Ses havuzu açılamadı: {e}"))?;
    let source = PcmStreamSource::new(rx, Arc::clone(&stop_flag), sample_rate, channels, chime);
    sink.append(source);
    sink.sleep_until_end();
    Ok(())
}

/// `etap-mys-agent --audio-player` modu: `stdin`'den ham PCM16 LE baytlarını okuyup çalar.
pub fn run_audio_player_from_stdin(sample_rate: u32, channels: u16, chime: bool) {
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(MAX_QUEUED_CHUNKS);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop_flag);

    let player_handle = std::thread::Builder::new()
        .name("etap-voice-rodio".to_string())
        .spawn(move || {
            if let Err(err) =
                play_stream_blocking(rx, stop_for_thread, sample_rate, channels, chime)
            {
                warn!("rodio ses çalma hatası: {err}");
            }
        });

    let mut stdin = std::io::stdin().lock();
    let mut buf = [0u8; 2560];
    let mut leftover: Option<u8> = None;

    loop {
        match stdin.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let mut slice = Vec::with_capacity(n + 1);
                if let Some(b) = leftover.take() {
                    slice.push(b);
                }
                slice.extend_from_slice(&buf[..n]);
                if slice.len() % 2 == 1 {
                    leftover = slice.pop();
                }
                if !slice.is_empty() {
                    let samples = pcm16_le_to_f32(&slice);
                    if tx.send(samples).is_err() {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }

    stop_flag.store(true, Ordering::Relaxed);
    drop(tx);
    if let Ok(handle) = player_handle {
        let _ = handle.join();
    }
}

enum ActiveBackend {
    InProcess {
        tx: SyncSender<Vec<f32>>,
        stop_flag: Arc<AtomicBool>,
    },
    #[cfg(target_os = "linux")]
    Subprocess {
        child: std::process::Child,
        stdin: Option<std::process::ChildStdin>,
    },
}

struct ActivePlayback {
    session_id: String,
    backend: ActiveBackend,
}

impl ActivePlayback {
    fn push(&mut self, bytes: &[u8]) {
        match &mut self.backend {
            ActiveBackend::InProcess { tx, .. } => {
                let samples = pcm16_le_to_f32(bytes);
                let _ = tx.try_send(samples);
            }
            #[cfg(target_os = "linux")]
            ActiveBackend::Subprocess { stdin, .. } => {
                if let Some(pipe) = stdin.as_mut() {
                    if pipe.write_all(bytes).is_err() {
                        *stdin = None;
                    }
                }
            }
        }
    }

    fn stop(mut self) {
        match &mut self.backend {
            ActiveBackend::InProcess { stop_flag, .. } => {
                stop_flag.store(true, Ordering::Relaxed);
            }
            #[cfg(target_os = "linux")]
            ActiveBackend::Subprocess { child, stdin } => {
                let _ = stdin.take();
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

/// Tahta ajanının canlı sesli anons oynatıcısı (thread-safe, preemption destekli).
#[derive(Clone, Default)]
pub struct VoicePlayer {
    active: Arc<Mutex<Option<ActivePlayback>>>,
}

impl VoicePlayer {
    pub fn new() -> Self {
        Self {
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// Yeni bir canlı sesli anons başlatır; varsa mevcut yayını anında keser.
    pub fn start(
        &self,
        session_id: String,
        sample_rate: u32,
        channels: u16,
        chime: bool,
        session: &SessionInfo,
    ) {
        self.stop_all();

        let rate = sample_rate.clamp(8_000, 48_000);
        let ch = channels.clamp(1, 2);

        info!(
            %session_id,
            sample_rate = rate,
            channels = ch,
            chime,
            active_user = ?session.active_user,
            "Canlı sesli anons oynatıcı başlatılıyor"
        );

        #[cfg(target_os = "linux")]
        if let Some(backend) = spawn_linux_user_audio_player(rate, ch, chime, session) {
            if let Ok(mut guard) = self.active.lock() {
                *guard = Some(ActivePlayback {
                    session_id,
                    backend,
                });
            }
            return;
        }

        #[cfg(not(target_os = "linux"))]
        let _ = session;

        let backend = spawn_in_process_player(rate, ch, chime);
        if let Ok(mut guard) = self.active.lock() {
            *guard = Some(ActivePlayback {
                session_id,
                backend,
            });
        }
    }

    /// İndirilen tam bir PCM16 ses kaydını arka planda çalar (varsa mevcut yayını keser).
    pub fn play_pcm_clip(
        &self,
        clip_id: String,
        sample_rate: u32,
        channels: u16,
        chime: bool,
        pcm_bytes: Vec<u8>,
        session: &SessionInfo,
    ) {
        self.stop_all();

        let rate = sample_rate.clamp(8_000, 48_000);
        let ch = channels.clamp(1, 2);

        info!(
            %clip_id,
            sample_rate = rate,
            channels = ch,
            chime,
            bytes = pcm_bytes.len(),
            "Kayıtlı ses anonsu çalınıyor"
        );

        #[cfg(target_os = "linux")]
        if let Some(mut backend) = spawn_linux_user_audio_player(rate, ch, chime, session) {
            if let ActiveBackend::Subprocess { ref mut stdin, .. } = backend {
                if let Some(mut pipe) = stdin.take() {
                    std::thread::Builder::new()
                        .name("etap-clip-writer".to_string())
                        .spawn(move || {
                            let _ = pipe.write_all(&pcm_bytes);
                        })
                        .ok();
                }
            }
            if let Ok(mut guard) = self.active.lock() {
                *guard = Some(ActivePlayback {
                    session_id: clip_id,
                    backend,
                });
            }
            return;
        }

        #[cfg(not(target_os = "linux"))]
        let _ = session;

        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_for_thread = Arc::clone(&stop_flag);
        let (tx, _rx_unused) = mpsc::sync_channel::<Vec<f32>>(1);

        let _ = std::thread::Builder::new()
            .name("etap-agent-clip".to_string())
            .spawn(move || {
                let mut samples = if chime {
                    generate_chime_samples(rate)
                } else {
                    Vec::new()
                };
                samples.extend(pcm16_le_to_f32(&pcm_bytes));

                let (clip_tx, clip_rx) = mpsc::sync_channel::<Vec<f32>>(2);
                let _ = clip_tx.send(samples);
                drop(clip_tx);

                if let Err(err) =
                    play_stream_blocking(clip_rx, stop_for_thread, rate, ch, false)
                {
                    warn!("Kayıtlı ses çalınamadı: {err}");
                }
            });

        if let Ok(mut guard) = self.active.lock() {
            *guard = Some(ActivePlayback {
                session_id: clip_id,
                backend: ActiveBackend::InProcess { tx, stop_flag },
            });
        }
    }

    /// Aktif canlı sesli anonsa ham PCM16 LE baytlarını iletir.
    pub fn push_pcm(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.active.lock() {
            if let Some(active) = guard.as_mut() {
                active.push(bytes);
            }
        }
    }

    /// Belirtilen oturum hâlâ aktifse çalmayı durdurur.
    pub fn stop(&self, session_id: &str) {
        let removed = if let Ok(mut guard) = self.active.lock() {
            if guard
                .as_ref()
                .map(|a| a.session_id == session_id)
                .unwrap_or(false)
            {
                guard.take()
            } else {
                None
            }
        } else {
            None
        };
        if let Some(active) = removed {
            debug!(%session_id, "Canlı sesli anons durduruldu");
            active.stop();
        }
    }

    /// Aktif sesli anonsu koşulsuz olarak durdurur (ör. bağlantı koptuğunda).
    pub fn stop_all(&self) {
        let removed = self.active.lock().ok().and_then(|mut g| g.take());
        if let Some(active) = removed {
            debug!(session_id = %active.session_id, "Canlı sesli anons sonlandırıldı");
            active.stop();
        }
    }
}

fn spawn_in_process_player(sample_rate: u32, channels: u16, chime: bool) -> ActiveBackend {
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(MAX_QUEUED_CHUNKS);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop_flag);

    let _ = std::thread::Builder::new()
        .name("etap-agent-voice".to_string())
        .spawn(move || {
            if let Err(err) =
                play_stream_blocking(rx, stop_for_thread, sample_rate, channels, chime)
            {
                warn!("Canlı ses oynatılamadı: {err}");
            }
        });

    ActiveBackend::InProcess { tx, stop_flag }
}

/// Linux'ta aktif/kilitli kullanıcı oturumu varken ses kartını tutan PipeWire/PulseAudio
/// sunucusuna erişebilmek için `etap-mys-agent --audio-player` sürecini o kullanıcının
/// `uid`/`gid` yetkisiyle başlatır.
#[cfg(target_os = "linux")]
fn spawn_linux_user_audio_player(
    sample_rate: u32,
    channels: u16,
    chime: bool,
    session: &SessionInfo,
) -> Option<ActiveBackend> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let (uid, gid) = (session.uid?, session.gid?);
    let runtime_dir = session
        .xdg_runtime_dir
        .clone()
        .unwrap_or_else(|| format!("/run/user/{uid}"));

    if !std::path::Path::new(&runtime_dir).exists() {
        return None;
    }

    let exe = std::env::current_exe().ok()?;
    let mut cmd = Command::new(exe);
    cmd.arg("--audio-player")
        .arg("--sample-rate")
        .arg(sample_rate.to_string())
        .arg("--channels")
        .arg(channels.to_string());
    if chime {
        cmd.arg("--chime");
    }

    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("XDG_RUNTIME_DIR", &runtime_dir);

    let pulse_sock = format!("{runtime_dir}/pulse/native");
    if std::path::Path::new(&pulse_sock).exists() {
        cmd.env("PULSE_SERVER", format!("unix:{pulse_sock}"));
    }
    if let Some(ref home) = session.home_dir {
        cmd.env("HOME", home);
    }
    if let Some(ref user) = session.active_user {
        cmd.env("USER", user);
    }

    cmd.uid(uid)
        .gid(gid)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    match cmd.spawn() {
        Ok(mut child) => {
            let stdin = child.stdin.take();
            Some(ActiveBackend::Subprocess { child, stdin })
        }
        Err(err) => {
            warn!("Kullanıcı oturumu ses oynatıcısı başlatılamadı, root ALSA deneniyor: {err}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pcm16_le_to_f32_conversion() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0i16.to_le_bytes());
        bytes.extend_from_slice(&16384i16.to_le_bytes());
        bytes.extend_from_slice(&(-32768i16).to_le_bytes());
        let samples = pcm16_le_to_f32(&bytes);
        assert_eq!(samples.len(), 3);
        assert!((samples[0] - 0.0).abs() < 1e-6);
        assert!((samples[1] - 0.5).abs() < 1e-4);
        assert!((samples[2] - (-1.0)).abs() < 1e-6);
    }

    #[test]
    fn test_generate_chime_samples_non_empty() {
        let samples = generate_chime_samples(16_000);
        assert!(samples.len() > 4_000);
        assert!(samples.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
    }

    #[test]
    fn test_pcm_stream_source_reads_and_stops() {
        let (tx, rx) = mpsc::sync_channel(4);
        let stop_flag = Arc::new(AtomicBool::new(false));
        tx.send(vec![0.25, -0.5]).unwrap();
        drop(tx);

        let src = PcmStreamSource::new(rx, stop_flag, 16_000, 1, false);
        let collected: Vec<f32> = src.collect();
        assert_eq!(collected, vec![0.25, -0.5]);
    }
}
