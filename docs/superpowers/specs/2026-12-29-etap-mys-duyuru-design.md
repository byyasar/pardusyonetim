# ETAP MYS (Rust) — Mimari ve İlk Hedef (Duyuru & Cevaplama) Tasarım Dokümanı

**Tarih:** 2026-12-29  
**Durum:** Taslak (İnceleme Bekliyor)  
**Referans:** `ETAP MYS 2.0 Kullanım Kılavuzu` (Bölüm 1–22, ilk hedef özellikle Bölüm 10: Mesajlar)

---

## 1. Amaç ve Neden

Okullardaki Pardus ETAP 23 etkileşimli tahtalarını tek bir merkezden yönetmek için ETAP MYS 2.0 kılavuzundaki yetenekleri modern, güvenilir ve tamamen **Rust** tabanlı bir mimariyle yeniden inşa ediyoruz.

İlk aşamada en yüksek günlük değeri üreten ve ilerideki tüm modüllerin (güç yönetimi, teneffüs panosu, acil durum, haftalık program, sistem durumu vb.) iletişim omurgasını oluşturacak **Duyuru Gönderme ve Cevaplama** sistemini kuracağız:
- Okul idaresi veya BTR öğretmeni tarayıcı üzerinden seçili tahtalara anlık duyuru gönderebilecek.
- Duyuru, tahtada ders işleyen öğretmenin ekranında dikkat çekici, sesli ve dokunmatik dostu bir pencere olarak açılacak.
- Öğretmen tek dokunuşla (*Okudum*, *Evet / Hayır*, *Hızlı Cevap*) veya kısa metinle yanıt verebilecek; tüm tahtaların yanıtları yönetici panelinde gerçek zamanlı tek tabloda izlenecek.

---

## 2. Hedefler, Kapsam Dışı ve Anti-Goals

### Başlangıç Hedefleri (Bu Tasarımın Kapsamı — MVP)
1. **Çekirdek Altyapı (Rust Workspace):** Merkezi sunucu (`server`), tahta ajanı (`agent`), dokunmatik bildirim penceresi (`popup`) ve ortak protokol (`protocol`).
2. **Cihaz Kaydı ve Canlı Durum:** Tahta ajanlarının sunucuya otomatik bağlanması, sınıf adı/IP/aktif kullanıcı/ekran kilidi bilgisini iletmesi ve çevrimiçi/çevrimdışı takibi.
3. **Etkileşimli Duyuru Gönderme:**
   - 3 cevap türü: **Cevapsız (Okundu onayı)**, **Evet / Hayır**, **Serbest Cevap + Hızlı Cevaplar**.
   - **Önemli** işareti (turuncu-kırmızı vurgu, "ÖNEMLİ" rozeti, çift uyarı sesi).
   - Hazır/son mesajlar listesi (son 10 mesaj) ve özelleştirilebilir hızlı cevap butonları (en fazla 6 adet).
   - Seçili tahtalara eşzamanlı gönderim.
4. **Tahta Ekranında Gösterim ve Cevaplama:**
   - Geri sayım çubuğu (Cevapsız: 30 sn, Cevaplı: 300 sn).
   - Dokunmatik ekrana uygun büyük butonlar, sesli uyarı (ses cihazı yoksa sessizce devam).
   - Ekran kilitliyse veya aktif oturum yoksa durumun sunucuya doğru raporlanması.
5. **Canlı Cevap İzleme ve Kayıt:**
   - Her duyuru için tahta bazlı canlı durum/cevap tablosu (sınıf, öğretmen/kullanıcı, durum, cevap, saat) ve *Evet / Hayır* özet sayaçları.
   - Ulaşılamayan tahtalara tek tıkla tekrar gönderme.
   - Excel uyumlu (UTF-8 BOM) CSV dışa aktarma.
   - Mesajların ve teslimat/cevap kayıtlarının SQLite'da kalıcı saklanması.
6. **Temel Güvenlik:**
   - Ajan–sunucu bağlantısında paylaşımlı belirteç (`AGENT_TOKEN`).
   - Web Paneli için yönetici girişi (kullanıcı adı + şifre, HttpOnly oturum çerezi).

### Kapsam Dışı (Orta ve İleri Hedeflere Ertelenenler)
- **Orta Hedefler:** Ağ taraması/cihaz onay akışı, grup yönetimi, güç yönetimi (kapat/yeniden başlat/kilitle/güncelle/WoL), toplu terminal komutu, dosya gönderme/açma/silme, web bağlantısı açma, masaüstü/kilit ekranı arka planı, kilit ekranı Duyuru Panosu, Haftalık Program (ders saatine göre otomatik kilit/zil/kapanma/tatil modu), kullanıcı/PIN/paket yönetimi.
- **İleri Hedefler:** Şifreli VNC ("Kilitle ve Bağlan"), Sınıf Görünümü (canlı ekran ızgarası), Teneffüs Panosu (slayt/video/PDF-PPTX), Acil Durum sistemi (deprem/yangın/tahliye, siren, kat krokisi), Sistem Durumu & Envanter, İşlem Geçmişi, Kullanım & Enerji/Tasarruf Raporları (grafikler, PDF, KVKK), `.deb` paketleme ve otomatik TLS sertifika yönetimi.

### Anti-Goals (Başarısızlık Kriterleri)
- Duyuru penceresi öğretmenin oturumunu kilitlememeli veya kapatılamaz olmamalı (kapatma `✕` veya süre aşımıyla her zaman kapanmalı).
- Ağ veya sunucu kesintisinde tahta ajanı çökmemeli; üstel geri çekilme (exponential backoff) ile otomatik yeniden bağlanmalı.
- Geliştirme ve test için gerçek Pardus tahtası zorunlu olmamalı; macOS veya Linux geliştirici makinesinde 1 sunucu + birden fazla yerel ajan başlatılarak uçtan uca test edilebilmeli.
- Kilit ekranında tam ekran gösterim (*Cevapsız mesajlarda kilit ekranı üstünde gösterim*) bu ilk MVP'de LightDM/greeter entegrasyonu gerektirdiği için tahta kilitliyken yalnızca `ScreenLocked` durumu raporlanır; kilit ekranı katmanı Orta Hedeflerdeki Duyuru Panosu ile birlikte eklenecektir.

---

## 3. Genel Kısıtlar (Global Constraints)

- **Dil ve Toolchain:** Rust (Edition 2021, stable).
- **Depo Yapısı:** Tek Cargo Workspace (`crates/protocol`, `crates/server`, `crates/agent`, `crates/popup`).
- **Hedef Platformlar:** Tahta tarafı Pardus ETAP 23 (Linux x86_64, X11); geliştirme ve test macOS (Apple Silicon / Intel) ve Linux.
- **Veritabanı:** SQLite (`sqlx` ile async erişim ve binary içine gömülü migration dosyaları).
- **Web Arayüzü:** Node.js / npm gerektirmez; saf HTML/CSS/JS dosyaları `rust-embed` ile `server` binary'sine gömülür.
- **Arayüz Dili:** Tüm Web Paneli ve tahta penceresi metinleri Türkçe.
- **Karakter ve Süre Limitleri:**
  - Duyuru metni: en fazla 1000 karakter, boş olamaz.
  - Hızlı cevaplar: en fazla 6 adet, her biri en fazla 40 karakter.
  - Cevapsız duyuru pencere süresi: 30 saniye.
  - Cevaplı (Evet/Hayır veya Serbest Cevap) duyuru pencere süresi: 300 saniye (5 dakika).
  - Son mesaj geçmişi önerisi: son 10 benzersiz mesaj; veritabanında saklama sınırsız (UI varsayılan son 100 duyuruyu listeler).

---

## 4. Değerlendirilen Yaklaşımlar

1. **Tek Cargo Workspace + Gömülü Hafif Web Paneli + `egui` Tahta Penceresi *(Seçilen)***
   - *Yapı:* `axum` + `sqlx` + `rust-embed` (sunucu ve web paneli tek binary) + `tokio-tungstenite` (ajan) + `eframe/egui` (cross-platform native popup).
   - *Ödünleşim:* Sıfır Node.js bağımlılığı, macOS ve Pardus'ta aynı kodla derleme/test, hızlı ilk teslimat. İleride çok karmaşık grafik ekranları gerekirse REST+WebSocket API bozulmadan ayrı bir frontend'e geçilebilir.
2. **Rust Backend/Ajan + Ayrı TypeScript Frontend (React/Svelte + Vite)**
   - *Ödünleşim:* İleri aşamalardaki karmaşık UI ekranları için güçlüdür ama ilk günden ikinci dil ve npm build zinciri ekler.
3. **%100 Rust + WebAssembly Frontend (Leptos/Dioxus)**
   - *Ödünleşim:* WASM derleme süreleri ve ekosistem sürtünmesi ilk hedefi gereksiz yere yavaşlatır.

**Seçim Nedeni:** Kullanıcının Rust odaklı isteğine en temiz uyan, tek çalışma alanında tüm sistemi kapsayan ve hem macOS'ta simülasyon hem Pardus'ta üretim çalıştırmasını mümkün kılan yapı 1. yaklaşımdır.

---

## 5. Mimari ve Bileşen Tasarımı

```
┌─────────────────────────┐          HTTP / WS (/ws/ui)           ┌────────────────────────────┐
│   Yönetici Tarayıcısı   │ ◄───────────────────────────────────► │     crates/server (Axum)   │
│  (Gömülü HTML/CSS/JS)   │          REST API (/api/*)            │  • SQLite (sqlx)           │
└─────────────────────────┘                                       │  • Bağlı Ajan Kayıt Defteri│
                                                                  │  • Gömülü Web Dosyaları    │
                                                                  └─────────────┬──────────────┘
                                                                                │ WebSocket (/ws/agent)
                                                                                │ Bearer <AGENT_TOKEN>
                                                                  ┌─────────────▼──────────────┐
                                                                  │    crates/agent (Daemon)   │
                                                                  │  • Otomatik Yeniden Bağlan │
                                                                  │  • 15 sn Heartbeat         │
                                                                  │  • Oturum/Kilit Kontrolü   │
                                                                  └─────────────┬──────────────┘
                                                                                │ stdin JSON / stdout JSON
                                                                  ┌─────────────▼──────────────┐
                                                                  │    crates/popup (egui)     │
                                                                  │  • Always-on-top Pencere   │
                                                                  │  • Geri Sayım & Ses        │
                                                                  │  • Okundu / E-H / Cevap    │
                                                                  └────────────────────────────┘
```

### 5.1. `crates/protocol` (Ortak Protokol)
Tüm bileşenlerin paylaştığı `serde` modelleri:

- **`ReplyType`**: `AckOnly` | `YesNo` | `FreeText`
- **`DeliveryStatus`**: `Pending` | `Unreachable` | `NoActiveSession` | `ScreenLocked` | `Read` | `Replied` | `Dismissed` | `TimedOut`
- **`AgentToServer`** (JSON tagged enum):
  - `Register { board_id: String, board_name: String, hostname: String, active_user: Option<String>, is_locked: bool, agent_version: String }`
  - `Heartbeat { active_user: Option<String>, is_locked: bool }`
  - `AnnouncementResult { announcement_id: String, status: DeliveryStatus, reply_text: Option<String>, teacher_name: Option<String>, responded_at: String }`
- **`ServerToAgent`** (JSON tagged enum):
  - `Registered { server_time: String }`
  - `ShowAnnouncement { announcement_id: String, body: String, reply_type: ReplyType, important: bool, quick_replies: Vec<String>, timeout_secs: u32 }`
  - `Ping`
- **`UiEvent`** (WebSocket `/ws/ui` üzerinden yönetici tarayıcılarına yayın):
  - `BoardUpdated(BoardSummary)`
  - `AnnouncementCreated(AnnouncementSummary)`
  - `DeliveryUpdated(DeliveryRecord)`
- **`PopupInput` / `PopupOutput`**: `agent` ile `popup` arasında stdin/stdout JSON sözleşmesi.

### 5.2. `crates/server` (Merkezi Sunucu ve Gömülü Web Paneli)
- **Yapılandırma (Ortam Değişkenleri / CLI):**
  - `BIND_ADDR` (varsayılan `0.0.0.0:8080`)
  - `DATABASE_URL` (varsayılan `sqlite://etap_mys.db?mode=rwc`)
  - `AGENT_TOKEN` (zorunlu veya ilk açılışta üretilip konsola yazdırılan paylaşımlı anahtar)
  - `ADMIN_USER` (varsayılan `admin`), `ADMIN_PASSWORD` (zorunlu veya varsayılan uyarı ile)
  - `COOKIE_SECURE` (varsayılan `false` — MVP'de yerel okul ağı (LAN) ve geliştirme ortamı için plain HTTP/WS kullanılır; ters vekil / HTTPS arkasında çalıştırıldığında `true` yapılır. Doğrudan TLS sonlandırma ve sertifika yönetimi ileri hedeflere bırakılmıştır.)
- **Veritabanı Şeması (SQLite):**
  - `boards`: `id (PK)`, `name`, `hostname`, `ip`, `active_user`, `is_locked`, `online`, `last_seen_at`, `created_at`
  - `announcements`: `id (UUID PK)`, `body`, `reply_type`, `important`, `quick_replies_json`, `created_by`, `created_at`
  - `deliveries`: `(announcement_id, board_id) PK`, `board_name_snapshot`, `teacher_name`, `status`, `reply_text`, `sent_at`, `updated_at` *(Not: `board_id` üzerinde `ON DELETE CASCADE` yoktur; bir tahta listeden kaldırıldığında geçmiş duyuru ve cevap kayıtları `board_name_snapshot` ile korunur.)*
  - `settings`: `key (PK)`, `value_json` (varsayılan hızlı cevaplar: `["Tamam", "Geliyorum", "Ders bitince", "Müsait değilim"]`, hazır şablonlar)
- **Tahta Kimliği, İsim Önceliği ve Silme Kuralları:**
  - `board_id`: Linux'ta `/etc/machine-id` (okunamazsa yerel yapılandırma dosyasında üretilip saklanan UUID); macOS/geliştirme modunda `--board-id` argümanı veya yerel UUID.
  - **İsim önceliği:** `Register` ilk kez geldiğinde `boards.name` ajanın gönderdiği `board_name` (hostname) ile doldurulur. Yönetici Web Panelinden sınıf adını düzenlediğinde bu isim kalıcıdır; ajan yeniden bağlandığında mevcut `boards.name` üzerine yazılmaz (yalnızca `hostname`, `ip`, `active_user`, `is_locked`, `online`, `last_seen_at` güncellenir).
  - **Listeden kaldırma:** `DELETE /api/boards/{id}` kaydı `boards` tablosundan siler, geçmiş `deliveries` satırlarına dokunmaz. Ajan çalışmaya devam ediyorsa bir sonraki bağlantısında yeniden kayıt olur.
- **Duyuru Gönderim Akışı:**
  1. Yönetici `POST /api/announcements` ile `{ board_ids, body, reply_type, important, quick_replies }` gönderir.
  2. Sunucu duyuruyu `announcements` tablosuna yazar.
  3. Her `board_id` için:
     - Tahta o an bağlıysa `deliveries` satırı `Pending` olarak açılır ve ajanın WebSocket kanalına `ShowAnnouncement` gönderilir.
     - Tahta bağlı değilse `deliveries` satırı doğrudan `Unreachable` olarak açılır.
  4. Bağlı Web UI istemcilerine `AnnouncementCreated` olayı yayınlanır.
  5. Ajanlardan `AnnouncementResult` geldikçe ilgili `deliveries` satırı güncellenir ve `DeliveryUpdated` olayı tüm bağlı Web UI'lara anlık itilir.
- **Tekrar Gönderme (`POST /api/announcements/{id}/retry`):**
  - Sadece `Unreachable` durumundaki (ve şu an çevrimiçi olmuş) tahtalara aynı duyuruyu yeniden gönderir; durumlarını `Pending` yapar.
- **CSV Dışa Aktarma (`GET /api/announcements/{id}/export.csv`):**
  - UTF-8 BOM (`\u{FEFF}`) başlığıyla; sütunlar: `Sınıf, Öğretmen, Durum, Cevap, Zaman`.
- **Web Paneli (Tek Sayfa, 3 Bölmeli — Kılavuzdaki Ana Yerleşime Uygun):**
  - **Sol/Orta Sütun (Cihaz Listesi):** Çevrimiçi (yeşil) tahtalar üstte, çevrimdışı (kırmızı) altta; aktif kullanıcı rozeti; *Tümü / Açık / Temizle* hızlı seçim; sınıf adı düzenleme ve listeden kaldırma.
  - **Sağ Üst (Yeni Duyuru):** Mesaj kutusu, hazır/son 10 mesaj açılır listesi, cevap türü seçici (*Cevapsız*, *Cevap yazılsın*, *Evet / Hayır*), *Önemli* kutusu, *Hızlı cevapları düzenle* penceresi, *Seçili Tahtalara Gönder* düğmesi.
  - **Sağ Alt (Gönderilen Duyurular ve Canlı Cevap Tablosu):** Solda geçmiş duyurular, sağda seçili duyurunun canlı tablosu, özet sayaçlar (*Okundu / Cevapladı / Evet / Hayır / Bekleniyor / Ulaşılamadı*), *Ulaşılamayanlara Tekrar Gönder* ve *Excel'e Aktar (CSV)* düğmeleri.

### 5.3. `crates/agent` (Tahta Ajanı)
- **Çalışma Modeli:** Hafif async `tokio` süreci. Pardus ETAP 23 tahtalarında `root` yetkili bir `systemd` sistem servisi olarak çalışır (bu sayede kimse oturum açmamışken bile çevrimiçi kalıp `NoActiveSession` raporlar ve orta hedeflerdeki güç/paket yönetimine hazır olur).
- **Yeniden Bağlanma:** Bağlantı koptuğunda 1s, 2s, 4s, 8s, 16s, maks 30s aralıklarla (jitter ile) otomatik yeniden bağlanır; bağlanınca `Register` mesajını yollar.
- **Oturum, Öğretmen Adı ve Kilit Algılama:**
  - **Linux (Pardus ETAP 23 — X11 + LightDM):** Aktif grafik oturumunu (`Type=x11`, `State=active`) `loginctl` ile tespit eder; `LockedHint` (ve varsa X11 ekran kilidi süreci) üzerinden kilit durumunu kontrol eder. Öğretmenin tam adı (`teacher_name`), Pardus ETAP'ta her öğretmenin kendi Linux kullanıcı hesabı olduğu için aktif kullanıcının `/etc/passwd` GECOS alanından (boşsa kullanıcı adından) okunur.
  - **macOS (Geliştirme/Test Modu):** Yerel test için mevcut kullanıcıyı aktif oturum kabul eder; `--board-id`, `--board-name`, `--teacher-name`, `--simulate-locked` ve `--simulate-no-session` CLI bayraklarıyla çoklu tahta ve kilitli/oturumsuz senaryolar tek makinede test edilebilir.
- **Popup Başlatma ve Kuyruklama:**
  - `ShowAnnouncement` geldiğinde ekran kilitli veya oturum yoksa anında `ScreenLocked` / `NoActiveSession` yanıtı döner.
  - Oturum açıksa `popup` alt sürecini başlatır: Linux'ta aktif oturum sahibinin `uid`/`gid` yetkilerine düşerek (`DISPLAY`, `XAUTHORITY`, `XDG_RUNTIME_DIR` ortam değişkenleriyle) o kullanıcının X11 oturumunda açar; macOS geliştirme modunda doğrudan mevcut kullanıcıyla açar. `PopupInput` JSON'ını stdin'e yazar, stdout'tan `PopupOutput` JSON'ını bekler (güvenlik ağı olarak `timeout_secs + 10s` üst sınırı).
  - Aynı anda iki duyuru gelirse çakışmaması için ajan içinde sıraya (FIFO) alınır: önceki kapanınca sıradaki açılır.

### 5.4. `crates/popup` (`eframe/egui` Bildirim Penceresi)
- **Görünüm:** Ekran ortasında, her zaman üstte (`always_on_top`), dokunmatik tahta için geniş yazı tipi ve büyük düğmeler.
- **Önemli Modu:** Turuncu-kırmızı kenarlık ve başlık şeridi, `⚠ ÖNEMLİ` rozeti.
- **Geri Sayım Çubuğu:** Alt kısımda kalan süreyi görsel bar + saniye olarak gösterir; süre 0 olunca pencere kapanır ve `TimedOut` döner.
- **Cevap Akışları:**
  - `AckOnly` (30 sn): Metin + büyük **Tamam, okudum** düğmesi -> `Read`. Süre dolarsa `TimedOut`.
  - `YesNo` (300 sn): Metin + büyük **Evet** / **Hayır** düğmeleri -> `Replied { reply_text: "Evet" | "Hayır" }`, üst köşede `✕` -> `Dismissed`.
  - `FreeText` (300 sn): Metin + hızlı cevap düğmeleri (tıklayınca anında `Replied` gönderir) + metin giriş kutusu + **Gönder** düğmesi + `✕` -> `Dismissed`.
- **Sesli Uyarı:** Pencere açılırken kısa uyarı sesi çalar (`important` ise iki kez). Ses çıkışı başarısız olursa (ör. headless test ortamı) hata vermez, sessizce devam eder.

---

## 6. Uzun Vadeli Yol Haritası (Bu Omurga Üzerine İnşa)

Bu tasarımda kurulan `protocol` + `server` + `agent` omurgası, sonraki hedeflere doğrudan genişleyecek şekilde planlanmıştır:

- **Orta Hedefler:**
  - `ServerToAgent` enum'una `PowerAction`, `RunCommand`, `OpenUrl`, `DeliverFile`, `SetWallpaper`, `UpdateSchedule` varyantları eklenir.
  - Web Paneli sol menüye *Güç*, *Araçlar*, *Duyuru Panosu*, *Haftalık Program*, *Kullanıcılar & PIN*, *Paketler*, *Komut* sayfaları eklenir.
  - `boards` tablosuna `group_name`, `mac_address`, `approved` sütunları eklenir.
- **İleri Hedefler:**
  - `agent` içine ekran görüntüsü yakalama (Sınıf Görünümü), SSH/VNC tünelleme, donanım telemetrisi (Sistem Durumu), tam ekran Acil Durum + siren ve Teneffüs Panosu modülleri eklenir.
  - Kullanım ve Enerji/Tasarruf raporları için oturum açma/kapama olayları SQLite'da biriktirilir ve grafik/PDF üretimi eklenir.

---

## 7. Uygulayıcıya Bırakılan Kararlar

- Web Panelinin görsel tasarım detayları (renk paleti, açık/koyu tema geçişi, duyarlı yerleşim ayrıntıları).
- Yapılandırılmış loglama kurulumu (`tracing` / `tracing-subscriber`).
- Ses bildirimi için crate seçimi (ör. basit sinüs tonu üreten `rodio` veya platforma göre fallback).
- Geliştirme için tek komutla 1 sunucu + 2-3 örnek ajan başlatan yardımcı betik veya `cargo` dokümantasyonu.
