# ETAP MYS (Rust) — Duyuru & Cevaplama Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Pardus ETAP 23 etkileşimli tahtaları için tamamen Rust tabanlı merkezi sunucu (`server` + gömülü Web Paneli), tahta ajanı (`agent`), dokunmatik bildirim penceresi (`popup`) ve ortak protokol (`protocol`) ile uçtan uca Duyuru Gönderme ve Cevaplama MVP'sini inşa etmek.

**Architecture:** Tek bir Cargo Workspace içinde 4 crate bulunur: `protocol` (serde modelleri ve doğrulama), `server` (Axum REST + `/ws/agent` + `/ws/ui` + SQLite `sqlx` + `rust-embed` Türkçe Web UI), `agent` (`tokio-tungstenite` istemci, 15 sn heartbeat, üstel geri çekilme, oturum/kilit algılama, FIFO popup kuyruğu) ve `popup` (`eframe/egui` always-on-top dokunmatik pencere + sesli uyarı).

**Tech Stack:** Rust (Edition 2021, stable), Tokio, Axum 0.7/0.8, SQLx (SQLite, bundled migrations), Serde/Serde JSON, tokio-tungstenite, rust-embed, eframe/egui, rodio (veya güvenli fallback), tracing.

**Spec:** `docs/superpowers/specs/2026-12-29-etap-mys-duyuru-design.md`

## Global Constraints

- Dil ve Toolchain: Rust Edition 2021, stable.
- Depo Yapısı: Tek Cargo Workspace (`crates/protocol`, `crates/server`, `crates/agent`, `crates/popup`).
- Hedef Platformlar: Tahta tarafı Pardus ETAP 23 (Linux x86_64, X11); geliştirme ve test macOS ve Linux.
- Veritabanı: SQLite (`sqlx` async, gömülü migration dosyaları).
- Web Arayüzü: Node.js / npm gerektirmez; saf HTML/CSS/JS `rust-embed` ile `server` binary'sine gömülür.
- Arayüz Dili: Tüm Web Paneli ve tahta penceresi metinleri Türkçe.
- Duyuru metni: en fazla 1000 karakter (Unicode char sayısı), boş veya sadece boşluk olamaz.
- Hızlı cevaplar: en fazla 6 adet, her biri en fazla 40 karakter, boş olamaz.
- Süre limitleri: Cevapsız (`AckOnly`) = 30 saniye; Cevaplı (`YesNo`, `FreeText`) = 300 saniye.
- Son mesaj geçmişi önerisi: son 10 benzersiz mesaj; UI varsayılan son 100 duyuruyu listeler.
- `deliveries` tablosunda `board_id` üzerinde `ON DELETE CASCADE` yoktur; tahta silinse de `board_name_snapshot` ile geçmiş korunur.
- İsim önceliği: `Register` ilk kez geldiğinde `boards.name = board_name`; yönetici ismi düzenledikten sonra sonraki `Register` mesajları `boards.name` alanını ezmez.
- CSV dışa aktarma: UTF-8 BOM (`\u{FEFF}`) başlığıyla; sütunlar `Sınıf,Öğretmen,Durum,Cevap,Zaman`.
- Güvenlik: Ajan bağlantısı `Authorization: Bearer <AGENT_TOKEN>`; Web Paneli oturum çerezi `HttpOnly` (`COOKIE_SECURE` varsayılan `false`).

## Review Focus

1. **Çok baytlı Türkçe karakterlerde uzunluk limiti:** 1000 karakter / 40 karakter kontrolü byte uzunluğu (`.len()`) yerine Unicode karakter sayısı (`.chars().count()`) ile yapılmalıdır (`ç, ğ, ı, İ, ö, ş, ü`). -> Task 1 testlerinde sabitlenir.
2. **CSV enjeksiyonu ve virgül/tırnak/yeni satır kaçışlama:** Öğretmen cevabında virgül, çift tırnak veya yeni satır bulunduğunda RFC 4180 uyumlu kaçışlama ve UTF-8 BOM bozulmamalıdır. -> Task 3 testlerinde sabitlenir.
3. **Tahta yeniden bağlanma ve silme yarışı:** Yönetici tarafından adı değiştirilen bir tahta yeniden bağlandığında adı eski haline dönmemeli; tahta silindiğinde geçmiş duyuru yanıtları kaybolmamalıdır. -> Task 2 ve Task 3 testlerinde sabitlenir.
4. **Aynı anda birden fazla duyuru gelmesi (FIFO):** Bir duyuru ekrandayken ikinci duyuru gelirse çakışmamalı, ilki kapanınca sıradaki açılmalıdır. -> Task 6 testlerinde sabitlenir.
5. **Ses cihazı olmayan / headless ortamda popup:** Ses çıkışı başarısız olsa bile popup çökmeden açılmalı ve geri sayım sonunda `TimedOut` döndürmelidir. -> Task 5 testlerinde sabitlenir.

---

### Task 1: Cargo Workspace ve `crates/protocol`

**Files:**
- Create: `Cargo.toml`
- Create: `crates/protocol/Cargo.toml`
- Create: `crates/protocol/src/lib.rs`
- Create: `crates/server/Cargo.toml` (iskelet), `crates/server/src/main.rs` (iskelet)
- Create: `crates/agent/Cargo.toml` (iskelet), `crates/agent/src/main.rs` (iskelet)
- Create: `crates/popup/Cargo.toml` (iskelet), `crates/popup/src/main.rs` (iskelet)

**Interfaces:**
- Consumes: Yok (ilk görev)
- Produces (`crates/protocol/src/lib.rs`):
  - Sabitler: `MAX_ANNOUNCEMENT_CHARS: usize = 1000`, `MAX_QUICK_REPLIES: usize = 6`, `MAX_QUICK_REPLY_CHARS: usize = 40`, `TIMEOUT_ACK_ONLY_SECS: u32 = 30`, `TIMEOUT_REPLY_SECS: u32 = 300`, `DEFAULT_QUICK_REPLIES: &[&str] = &["Tamam", "Geliyorum", "Ders bitince", "Müsait değilim"]`
  - Enumlar: `ReplyType` (`AckOnly`, `YesNo`, `FreeText` + `default_timeout_secs(&self) -> u32`), `DeliveryStatus` (`Pending`, `Unreachable`, `NoActiveSession`, `ScreenLocked`, `Read`, `Replied`, `Dismissed`, `TimedOut` + `label_tr(&self) -> &'static str`)
  - Mesajlar (JSON `#[serde(tag = "type")]`): `AgentToServer`, `ServerToAgent`, `UiEvent`
  - Özet/Kayıt yapıları: `BoardSummary`, `AnnouncementSummary`, `DeliveryRecord`, `PopupInput`, `PopupOutput`
  - Doğrulama: `validate_announcement_body(body: &str) -> Result<String, ProtocolError>`, `validate_quick_replies(replies: &[String]) -> Result<Vec<String>, ProtocolError>`

- [ ] **Step 1: Workspace ve crate iskeletlerini oluştur**
  - Root `Cargo.toml` içinde `members = ["crates/protocol", "crates/server", "crates/agent", "crates/popup"]`, `resolver = "2"`, `workspace.package` (edition = "2021") tanımla.
  - `crates/protocol/Cargo.toml` içine `serde` (`derive`), `serde_json`, `thiserror` ekle.
  - `server`, `agent`, `popup` için minimal `Cargo.toml` ve `fn main() {}` iskeletlerini oluştur ki `cargo test --workspace` çalışsın.

- [ ] **Step 2: `crates/protocol/src/lib.rs` için başarısız testleri yaz (TDD RED)**
  - `test_agent_and_server_messages_json_roundtrip`: `AgentToServer::Register`, `Heartbeat`, `AnnouncementResult` ve `ServerToAgent::Registered`, `ShowAnnouncement`, `Ping` roundtrip.
  - `test_popup_io_json_roundtrip`: `PopupInput` ve `PopupOutput` roundtrip.
  - `test_reply_type_timeouts`: `AckOnly` -> 30, `YesNo` -> 300, `FreeText` -> 300.
  - `test_validate_announcement_body_unicode_and_limits`: Boş/whitespace reddedilir; 1000 Türkçe karakter (`ş`) kabul edilir; 1001 karakter reddedilir.
  - `test_validate_quick_replies_limits`: En fazla 6 adet, her biri en fazla 40 Unicode karakter; 7 adet veya 41 karakter veya boş eleman reddedilir.

- [ ] **Step 3: Testlerin başarısız olduğunu doğrula**
  - Run: `cargo test -p protocol`

- [ ] **Step 4: `crates/protocol/src/lib.rs` uygulamasını yaz (TDD GREEN)**
  - Tüm tipleri, `serde` tag'lerini, `label_tr`, `default_timeout_secs`, `ProtocolError` ve doğrulama fonksiyonlarını implement et.

- [ ] **Step 5: Workspace testlerini çalıştır ve commit at**
  - Run: `cargo test --workspace`
  - Expected: Tüm testler PASS, derleme uyarısı yok.
  - Commit: `feat(protocol): initialize workspace and shared protocol types`

---

### Task 2: `crates/server` — SQLite Veritabanı Katmanı ve Migration'lar

**Files:**
- Modify: `crates/server/Cargo.toml`
- Create: `crates/server/migrations/0001_init.sql`
- Create: `crates/server/src/db.rs`
- Create: `crates/server/src/lib.rs`

**Interfaces:**
- Consumes: `protocol::{ReplyType, DeliveryStatus, BoardSummary, AnnouncementSummary, DeliveryRecord, DEFAULT_QUICK_REPLIES}`
- Produces (`crates/server/src/db.rs`):
  - `Db` struct (`SqlitePool` sarmalayıcı)
  - `Db::connect(database_url: &str) -> Result<Self, DbError>` (otomatik `sqlx::migrate!("./migrations")` çalıştırır)
  - `Db::upsert_board_on_register(&self, board_id: &str, board_name: &str, hostname: &str, ip: &str, active_user: Option<&str>, is_locked: bool) -> Result<BoardSummary, DbError>`
  - `Db::update_board_heartbeat(&self, board_id: &str, active_user: Option<&str>, is_locked: bool) -> Result<Option<BoardSummary>, DbError>`
  - `Db::set_board_offline(&self, board_id: &str) -> Result<Option<BoardSummary>, DbError>`
  - `Db::set_all_boards_offline(&self) -> Result<(), DbError>`
  - `Db::list_boards(&self) -> Result<Vec<BoardSummary>, DbError>` (online DESC, name ASC)
  - `Db::get_board(&self, board_id: &str) -> Result<Option<BoardSummary>, DbError>`
  - `Db::rename_board(&self, board_id: &str, new_name: &str) -> Result<Option<BoardSummary>, DbError>`
  - `Db::delete_board(&self, board_id: &str) -> Result<bool, DbError>`
  - `Db::create_announcement(&self, body: &str, reply_type: ReplyType, important: bool, quick_replies: &[String], created_by: &str, targets: &[(String, bool)]) -> Result<(AnnouncementSummary, Vec<DeliveryRecord>), DbError>` (`targets`: `(board_id, is_online)`)
  - `Db::list_announcements(&self, limit: i64) -> Result<Vec<AnnouncementSummary>, DbError>`
  - `Db::get_announcement_with_deliveries(&self, announcement_id: &str) -> Result<Option<(AnnouncementSummary, Vec<DeliveryRecord>)>, DbError>`
  - `Db::update_delivery_result(&self, announcement_id: &str, board_id: &str, status: DeliveryStatus, reply_text: Option<&str>, teacher_name: Option<&str>, responded_at: &str) -> Result<Option<DeliveryRecord>, DbError>`
  - `Db::mark_unreachable_for_retry(&self, announcement_id: &str, online_board_ids: &[String]) -> Result<Vec<DeliveryRecord>, DbError>`
  - `Db::list_recent_unique_messages(&self, limit: i64) -> Result<Vec<String>, DbError>`
  - `Db::get_quick_replies(&self) -> Result<Vec<String>, DbError>`
  - `Db::set_quick_replies(&self, replies: &[String]) -> Result<Vec<String>, DbError>`

- [ ] **Step 1: `crates/server/Cargo.toml` bağımlılıklarını ve `0001_init.sql` şemasını oluştur**
  - `sqlx` (`runtime-tokio`, `sqlite`, `migrate`, `macros`), `chrono`, `uuid` (`v4`), `serde`, `serde_json`, `thiserror`, `tokio`.
  - `0001_init.sql`: `boards`, `announcements`, `deliveries` (`ON DELETE CASCADE` YOK), `settings` (varsayılan `quick_replies` satırı).

- [ ] **Step 2: `crates/server/src/db.rs` için başarısız testleri yaz (TDD RED)**
  - `test_register_preserves_admin_renamed_board_name`: İlk kayıtta `board_name` atanır, `rename_board` sonrası tekrar `upsert_board_on_register` çağrıldığında yönetici ismi korunur.
  - `test_list_boards_orders_online_first`: Çevrimiçi tahtalar üstte, çevrimdışı tahtalar altta.
  - `test_delete_board_preserves_delivery_history`: Tahta silindikten sonra `get_announcement_with_deliveries` içinde `board_name_snapshot` ve cevap korunur.
  - `test_create_announcement_and_retry_unreachable`: Çevrimiçi tahtaya `Pending`, çevrimdışına `Unreachable` yazılır; sonradan çevrimiçi olunca `mark_unreachable_for_retry` sadece `Unreachable` olanı `Pending` yapar.
  - `test_recent_unique_messages_returns_latest_10_unique`: Yinelenen mesajlar tekilleştirilir, en yeniler üstte, maks 10 döner.
  - `test_quick_replies_default_and_update`: Varsayılan 4 hızlı cevap gelir ve güncellenebilir.

- [ ] **Step 3: Testlerin başarısız olduğunu doğrula, sonra `db.rs` implementasyonunu yaz (TDD GREEN)**
  - Run: `cargo test -p server db::tests`

- [ ] **Step 4: Tüm testleri doğrula ve commit at**
  - Run: `cargo test --workspace`
  - Commit: `feat(server): add sqlite migrations and database repository`

---

### Task 3: `crates/server` — Yapılandırma, Auth, REST API, CSV Export ve WebSocket'ler

**Files:**
- Modify: `crates/server/Cargo.toml`
- Create: `crates/server/src/config.rs`
- Create: `crates/server/src/auth.rs`
- Create: `crates/server/src/state.rs`
- Create: `crates/server/src/ws.rs`
- Create: `crates/server/src/api.rs`
- Modify: `crates/server/src/lib.rs`
- Modify: `crates/server/src/main.rs`

**Interfaces:**
- Consumes: `protocol::*`, `server::db::Db`
- Produces:
  - `Config::from_env() -> Config` (`BIND_ADDR`, `DATABASE_URL`, `AGENT_TOKEN`, `ADMIN_USER`, `ADMIN_PASSWORD`, `COOKIE_SECURE`)
  - `AppState` (`db`, `config`, `agents`, `ui_tx`, `sessions`)
  - `build_router(state: Arc<AppState>) -> axum::Router`
  - REST endpoints:
    - `POST /api/login`, `POST /api/logout`, `GET /api/me`
    - `GET /api/boards`, `PATCH /api/boards/{id}`, `DELETE /api/boards/{id}`
    - `GET /api/announcements`, `POST /api/announcements`, `GET /api/announcements/{id}`, `POST /api/announcements/{id}/retry`, `GET /api/announcements/{id}/export.csv`
    - `GET /api/messages/recent`
    - `GET /api/settings/quick-replies`, `PUT /api/settings/quick-replies`
  - WebSocket endpoints:
    - `GET /ws/agent` (`Authorization: Bearer <AGENT_TOKEN>`)
    - `GET /ws/ui` (oturum çerezi doğrulamalı)

- [ ] **Step 1: `Cargo.toml`'a `axum` (`ws`), `tower-http`, `tracing`, `tracing-subscriber`, `rand` (veya `uuid` session token) ekle**
- [ ] **Step 2: Entegrasyon testlerini yaz (TDD RED) (`crates/server/tests/api_and_ws.rs`)**
  - `test_auth_login_cookie_and_protected_endpoints`: Giriş yapmadan `/api/boards` 401 döner; `/api/login` HttpOnly çerez verir; çerezle `/api/boards` 200 döner.
  - `test_agent_ws_auth_register_and_announcement_flow`: Yanlış token 401; doğru `Bearer` token ile ajan bağlanır, `Register` gönderir; yönetici `POST /api/announcements` atar; ajan `ShowAnnouncement` alır ve `AnnouncementResult` döner; `/api/announcements/{id}` güncel cevabı döner; `/ws/ui` üzerinden `DeliveryUpdated` olayı gelir.
  - `test_retry_unreachable_and_csv_export_bom_escaping`: Ulaşılamayan tahta sonradan bağlanıp retry edilince `ShowAnnouncement` alır; `export.csv` UTF-8 BOM (`\u{FEFF}`) ile başlar, `Sınıf,Öğretmen,Durum,Cevap,Zaman` başlığına sahiptir ve virgül/tırnak/yeni satır içeren cevabı RFC 4180 kurallarına göre kaçışlar.
- [ ] **Step 3: `config.rs`, `auth.rs`, `state.rs`, `ws.rs`, `api.rs`, `lib.rs`, `main.rs` dosyalarını implement et (TDD GREEN)**
  - `main.rs` açılışta `set_all_boards_offline()` çağırır, `AGENT_TOKEN` veya `ADMIN_PASSWORD` verilmemişse rastgele/varsayılan uyarı ile konsola basar.
- [ ] **Step 4: Tüm testleri çalıştır ve commit at**
  - Run: `cargo test --workspace`
  - Commit: `feat(server): implement auth, rest api, csv export, and websockets`

---

### Task 4: `crates/server` — Gömülü Türkçe Web Paneli (`rust-embed`)

**Files:**
- Modify: `crates/server/Cargo.toml` (`rust-embed`, `mime_guess`)
- Create: `crates/server/src/static_files.rs`
- Create: `crates/server/web/index.html`
- Create: `crates/server/web/styles.css`
- Create: `crates/server/web/app.js`
- Modify: `crates/server/src/lib.rs` (fallback / static route ekle)

**Interfaces:**
- Consumes: Task 3 REST API ve `/ws/ui`
- Produces: `/` üzerinden sunulan, binary'ye gömülü tek sayfa Türkçe yönetim paneli

- [ ] **Step 1: Gömülü Web UI erişim testini yaz (TDD RED)**
  - `crates/server/tests/static_ui.rs`: `GET /` 200 ve `text/html` döner, içinde `ETAP MYS` geçer; `GET /app.js` ve `GET /styles.css` 200 döner.
- [ ] **Step 2: `static_files.rs` ve `web/` dosyalarını oluştur (TDD GREEN)**
  - `index.html`, `styles.css`, `app.js`:
    - Giriş formu (kullanıcı adı/şifre, hata bildirimi).
    - 3 bölmeli yerleşim:
      1. **Cihaz Listesi**: Çevrimiçi (yeşil) üstte, çevrimdışı (kırmızı) altta, aktif kullanıcı ve kilit rozeti, *Tümü / Açık / Temizle* hızlı seçim, sınıf adı düzenleme, listeden kaldırma.
      2. **Yeni Duyuru**: Mesaj metni + `0 / 1000` karakter sayacı, *Son 10 Mesaj* açılır listesi, cevap türü (*Cevapsız*, *Cevap yazılsın*, *Evet / Hayır*), *Önemli* kutusu, *Hızlı cevapları düzenle* penceresi (maks 6, her biri maks 40 karakter), *Seçili Tahtalara Gönder* düğmesi.
      3. **Gönderilen Duyurular ve Canlı Cevap Tablosu**: Geçmiş duyuru listesi (son 100), seçili duyurunun canlı tablosu (`Sınıf`, `Öğretmen`, `Durum`, `Cevap`, `Zaman`), özet sayaçlar (*Okundu*, *Cevapladı*, *Evet*, *Hayır*, *Bekleniyor*, *Ulaşılamadı*), *Ulaşılamayanlara Tekrar Gönder* ve *Excel'e Aktar (CSV)* düğmeleri.
    - `/ws/ui` bağlantısı + koparsa otomatik yeniden bağlanma.
- [ ] **Step 3: Testleri çalıştır ve commit at**
  - Run: `cargo test --workspace`
  - Commit: `feat(server): embed turkish web management panel`

---

### Task 5: `crates/popup` — `eframe/egui` Dokunmatik Bildirim Penceresi ve Sesli Uyarı

**Files:**
- Modify: `crates/popup/Cargo.toml`
- Create: `crates/popup/src/state.rs`
- Create: `crates/popup/src/audio.rs`
- Modify: `crates/popup/src/main.rs`

**Interfaces:**
- Consumes: `protocol::{PopupInput, PopupOutput, ReplyType, DeliveryStatus}`
- Produces:
  - `crates/popup/src/state.rs`: `PopupState::new(input: PopupInput)`, `tick(&mut self, elapsed_secs: f32) -> Option<PopupOutput>`, `acknowledge(&mut self) -> PopupOutput`, `answer_yes_no(&mut self, yes: bool) -> PopupOutput`, `submit_reply(&mut self, text: String) -> Option<PopupOutput>`, `dismiss(&mut self) -> PopupOutput`, `remaining_secs(&self) -> f32`, `progress(&self) -> f32`
  - `crates/popup/src/audio.rs`: `play_alert_sound(important: bool)` (hata vermez, ses cihazı yoksa sessizce döner)
  - `popup` binary: stdin'den tek JSON `PopupInput` okur, `eframe/egui` always-on-top pencere açar, sonuç oluşunca stdout'a tek satır `PopupOutput` JSON yazar ve kapanır.

- [ ] **Step 1: `crates/popup/Cargo.toml` içine `eframe`, `serde_json`, `rodio` (veya platform-güvenli ses oynatıcı) ekle**
- [ ] **Step 2: `state.rs` ve `audio.rs` için başarısız testleri yaz (TDD RED)**
  - `test_ack_only_read_and_timeout`: `acknowledge()` -> `DeliveryStatus::Read`; süre dolunca `tick` -> `DeliveryStatus::TimedOut`.
  - `test_yes_no_and_dismiss`: `answer_yes_no(true)` -> `Replied("Evet")`, `false` -> `Replied("Hayır")`, `dismiss()` -> `Dismissed`.
  - `test_free_text_quick_reply_and_empty_guard`: Boş/whitespace metin gönderilmez (`None`), geçerli metin `Replied` döner.
  - `test_audio_alert_does_not_panic_without_device`: `play_alert_sound(false)` ve `play_alert_sound(true)` paniklemez.
- [ ] **Step 3: `state.rs`, `audio.rs`, `main.rs` dosyalarını implement et (TDD GREEN)**
  - Pencere özellikleri: ekran ortası, `always_on_top`, büyük dokunmatik yazı tipi/butonlar, `important` ise turuncu-kırmızı çerçeve + `⚠ ÖNEMLİ` rozeti, altta geri sayım çubuğu ve kalan saniye, Türkçe düğmeler (`Tamam, okudum`, `Evet`, `Hayır`, `Gönder`, `✕`).
- [ ] **Step 4: Derleme ve testleri doğrula, commit at**
  - Run: `cargo test --workspace && cargo build -p popup`
  - Commit: `feat(popup): implement egui touch announcement popup and alert audio`

---

### Task 6: `crates/agent` — Tahta Ajanı ve Geliştirme Demo Betiği

**Files:**
- Modify: `crates/agent/Cargo.toml`
- Create: `crates/agent/src/config.rs`
- Create: `crates/agent/src/session.rs`
- Create: `crates/agent/src/popup_runner.rs`
- Create: `crates/agent/src/ws_client.rs`
- Create: `crates/agent/src/lib.rs`
- Modify: `crates/agent/src/main.rs`
- Create: `scripts/dev-demo.sh`

**Interfaces:**
- Consumes: `protocol::*`, `popup` binary yolu
- Produces:
  - `AgentConfig` (`server_url`, `token`, `board_id`, `board_name`, `teacher_name_override`, `popup_bin`, `simulate_locked`, `simulate_no_session`)
  - `SessionInfo` ve `detect_session(&AgentConfig) -> SessionInfo` (Linux `loginctl` + `/etc/passwd` GECOS; macOS yerel kullanıcı + simülasyon bayrakları)
  - `PopupRunner` trait + `ProcessPopupRunner` (stdin/stdout JSON, `timeout_secs + 10s` güvenlik ağı, Linux'ta uid/gid düşürme ve X11 env)
  - `AnnouncementQueue` (FIFO kuyruk, eşzamanlı duyuruları sıraya alır, `ScreenLocked`/`NoActiveSession` kısa devre yapar)
  - `run_agent(config: AgentConfig)` (1s..30s üstel geri çekilme + jitter, 15 sn heartbeat)
  - `scripts/dev-demo.sh` (1 sunucu + 2 yerel ajan başlatır)

- [ ] **Step 1: `crates/agent/Cargo.toml` bağımlılıklarını ekle** (`tokio`, `tokio-tungstenite`, `futures-util`, `clap`, `serde`, `serde_json`, `chrono`, `uuid`, `tracing`, `tracing-subscriber`, `rand`, `hostname`, `protocol`)
- [ ] **Step 2: Birim ve kuyruk testlerini yaz (TDD RED)**
  - `test_parse_passwd_gecos`: `/etc/passwd` satırından GECOS tam ad ayrıştırma ve boşsa kullanıcı adına düşme.
  - `test_parse_loginctl_output`: `loginctl` çıktısından aktif X11 oturumunu ve `LockedHint` bilgisini doğru okuma.
  - `test_announcement_queue_fifo_and_short_circuit`:
    - Kilitli oturumda popup açmadan anında `ScreenLocked` döner.
    - Aktif oturum yokken popup açmadan anında `NoActiveSession` döner.
    - İki duyuru eşzamanlı geldiğinde FIFO sırayla (ilki bitmeden ikincisi başlamadan) işlenir.
  - `test_backoff_delay_bounds`: Üstel geri çekilme 1s..30s aralığında kalır.
- [ ] **Step 3: `config.rs`, `session.rs`, `popup_runner.rs`, `ws_client.rs`, `lib.rs`, `main.rs` ve `scripts/dev-demo.sh` dosyalarını implement et (TDD GREEN)**
- [ ] **Step 4: Tüm workspace testlerini ve build'i doğrula, commit at**
  - Run: `cargo test --workspace && cargo build --workspace`
  - Commit: `feat(agent): implement board daemon, fifo popup queue, and dev demo script`
