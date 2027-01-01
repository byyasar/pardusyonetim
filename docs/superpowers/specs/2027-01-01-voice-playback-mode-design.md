# Sesli Mesaj ve Canlı Anons Oynatma Modu Tasarımı

## Amaç
Yöneticinin Web UI üzerinden **Sesli Mesaj (Ses Kaydı)** ve **Canlı Mikrofon Anonsu** gönderirken iki oynatma modundan birini seçebilmesini sağlamak:
1. **Otomatik Oynat (`auto_play`):** Ses tahtada hemen arka planda çalar (mevcut davranış).
2. **Tahtada Oynatıcı Göster (`player`):**
   - **Sesli Mesaj (Ses Kaydı):** Tahta ekranında etkileşimli bir ses oynatıcı penceresi açılır (`▶ Oynat / ⏸ Duraklat`, `↺ Baştan`, ilerleme çubuğu, `✕ Kapat`); öğretmen dilediği anda dinler.
   - **Canlı Mikrofon Anonsu:** Canlı ses çalarken tahta ekranında canlı yayın göstergesi, geçen süre ve `🔇 Sesi Kapat` düğmesi içeren bilgi/kontrol penceresi açılır; yönetici anonsu durdurunca otomatik kapanır, öğretmen `🔇 Sesi Kapat` derse o tahtada ses susturulur.

## Kapsam ve Hedefler
- **Kapsam:** `crates/protocol`, `crates/server`, `crates/agent`, `crates/popup` (Pardus `egui` + Windows Win32), `crates/server/web/`.
- **Geriye Dönük Uyumluluk:** Tüm yeni protokol alanları `#[serde(default)]` ile tanımlanır (`AudioPlaybackMode::AutoPlay` varsayılan); eski ajanlar veya eski API istemcileri kırılmadan çalışmaya devam eder.
- **Ek Bağımlılık Yok:** WAV PCM16 ayrıştırma saf Rust ile yapılır ve `crates/popup`'ta zaten mevcut olan `rodio::Sink` + `SamplesBuffer` kullanılır.

## Değerlendirilen Yaklaşımlar
1. **Canlı anons için bilgi + susturma penceresi, ses kaydı için etkileşimli oynatıcı (Seçilen — Seçenek A):** Canlı anonsun gerçek zamanlı doğasını korurken tahtada görsel kontrol sunar; ses kaydında ise öğretmene tam oynat/duraklat/tekrar kontrolü verir.
2. **Canlı anonsun da oynat onayı beklemesi (Seçenek B):** Canlı yayının başlangıcının kaçırılmasına yol açacağı için elendi.

## Mimari Tasarım

### 1. Protokol (`crates/protocol/src/lib.rs`)
- `AudioPlaybackMode` enum (`AutoPlay` [default], `Player`), `#[serde(rename_all = "snake_case")]`.
- `ServerToAgent::VoiceStart` içine `#[serde(default)] playback_mode: AudioPlaybackMode` ve `#[serde(default)] title: Option<String>`.
- `ServerToAgent::PlayAudioClip` içine `#[serde(default)] playback_mode: AudioPlaybackMode` ve `#[serde(default)] title: Option<String>`.
- `VoiceClientControl::Start` içine `#[serde(default)] playback_mode: AudioPlaybackMode`.
- `PopupInput` içine `#[serde(default)] audio_player: Option<AudioPlayerSpec>`:
  - `AudioPlayerSpec { kind: AudioPlayerKind, title: String, subtitle: Option<String> }`
  - `AudioPlayerKind::Clip { wav_path: String, chime: bool }`
  - `AudioPlayerKind::Live { session_id: String }`

### 2. Sunucu (`crates/server/src/media.rs`, `crates/server/src/voice.rs`)
- `UploadRecordingQuery` ve `ReplayRecordingRequest` içine `#[serde(default)] playback_mode: AudioPlaybackMode` eklenir; `PlayAudioClip` mesajına `playback_mode` ve `title: Some(clip.name)` aktarılır.
- `voice.rs` içinde `VoiceClientControl::Start { playback_mode, .. }` değeri `ServerToAgent::VoiceStart` mesajına `title: Some(format!("Canlı Anons — {admin}"))` ile aktarılır.

### 3. Ajan (`crates/agent/`)
- **`PlayAudioClip`:**
  - `AutoPlay`: Mevcut akış (indir → doğrula → arka planda çal).
  - `Player`: İndir → SHA-256 doğrula → geçici `.wav` dosyasına kaydet → `popup` sürecini `AudioPlayerKind::Clip` ile başlat → `popup` kapandığında geçici dosyayı sil.
- **`VoiceStart` / `VoiceStop`:**
  - `AutoPlay`: Mevcut akış (`voice_player.start(...)`).
  - `Player`: `voice_player.start(...)` ile sesi başlat + ayrı bir takip edilen `popup` alt sürecini `AudioPlayerKind::Live` ile aç.
    - `VoiceStop { session_id }` geldiğinde çalışan canlı anons popup süreci sonlandırılır.
    - Öğretmen canlı anons penceresinde `🔇 Sesi Kapat` düğmesine basarsa (`PopupOutput::Dismissed`), ajan o tahtada `voice_player.stop(&session_id)` çağırır.

### 4. Popup Oynatıcı (`crates/popup/`)
- Yeni `crates/popup/src/player.rs` (platform-bağımsız WAV PCM16 ayrıştırıcı + `rodio::Sink` tabanlı `ClipPlayer`: `play`, `pause`, `toggle`, `restart`, `is_playing`, `elapsed_secs`, `duration_secs`, `progress`, birim testli).
- **Pardus / Linux (`main.rs` — `egui`):** `audio_player: Some(...)` durumunda temiz bir oynatıcı arayüzü (Clip: başlık, süre, ilerleme çubuğu, `▶ Oynat / ⏸ Duraklat`, `↺ Baştan`, `✕ Kapat`; Live: `● CANLI ANONS` rozeti, geçen süre, `🔇 Sesi Kapat`).
- **Windows (`win32_ui.rs`):** Aynı `ClipPlayer` motoruyla Win32 native oynatıcı penceresi (Clip: `▶ Oynat / ⏸ Duraklat`, `↺ Baştan`, `✕ Kapat`, ilerleme çubuğu; Live: `● CANLI ANONS`, geçen süre, `🔇 Sesi Kapat`).

### 5. Web UI (`crates/server/web/`)
- **Sesli Anons** sayfasında hem Canlı Mikrofon Anonsu hem Ses Kaydı bölümünde **Oynatma Modu** seçici (`🔊 Otomatik Oynat` / `🎛️ Tahtada Oynatıcı Göster`).
- Seçilen mod `/ws/voice` (`Start.playback_mode`), `POST /api/voice/recordings?playback_mode=...` ve `POST /api/voice/recordings/{id}/play` (`{ playback_mode }`) isteklerine gönderilir.

## Doğrulama Planı
- Protokol serileştirme/geriye dönük uyumluluk testleri (`crates/protocol`).
- `ClipPlayer` ve WAV ayrıştırıcı birim testleri (`crates/popup`).
- `cargo test --workspace`, `cargo check -p popup --target x86_64-pc-windows-gnu` ve `node --check crates/server/web/app.js`.
