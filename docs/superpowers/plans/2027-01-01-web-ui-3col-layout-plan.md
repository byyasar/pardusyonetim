# Web Yönetim Paneli 3 Sütunlu Ekran Yerleşimi Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ETAP MYS web yönetim panelini (`crates/server/web/`) ETAP MYS 2.0 Kullanım Kılavuzu'ndaki 3 sütunlu ekran yerleşimine (Sol Menü + Orta Sabit Cihaz Listesi + Sağ Sayfa İçeriği) taşıyarak 6 aktif sayfada tutarlı, aranabilir ve açık/koyu temalı bir arayüz sunmak.

**Architecture:** `index.html` 3 sütunlu sabit kabuk (`app-sidebar`, `devices-column`, `content-column`) ve 6 sayfa görünümü (`messages`, `voice`, `screens`, `signage`, `tools`, `power`) olarak yeniden yapılandırılır; `styles.css` kılavuzdaki açık/koyu tema görsel dilini ve 3 sütunlu responsive ızgarayı uygular; `app.js` 6 sayfalık navigasyon, canlı cihaz arama, kapalı seçim, tema kalıcılığı ve Güç & Erişim VNC bağlantılarını mevcut tüm arka uç API ve WebSocket akışlarını koruyarak bağlar.

**Tech Stack:** Vanilla HTML5, CSS3 (CSS Custom Properties + Grid/Flex), Vanilla JS (`crates/server/web/`), Rust `axum` static embed + `crates/server/tests/static_ui.rs`.

**Spec:** [2027-01-01-web-ui-3col-layout-design.md](file:///Users/ysrmacbook/Desktop/pardusyonetim/docs/superpowers/specs/2027-01-01-web-ui-3col-layout-design.md)

## Global Constraints

- Arka uç API'leri, WebSocket mesaj protokolü, veritabanı şeması ve tüm mevcut modal pencereleri değişmeden çalışmaya devam eder.
- Sol menüde yalnızca mevcut arka uçla çalışan 6 sayfa yer alır: **Mesajlar**, **Sesli Anons**, **Sınıf Görünümü**, **Duyuru Panosu**, **Araçlar**, **Güç ve Erişim**.
- Orta cihaz listesi tüm 6 sayfada görünür kalır; canlı arama, grup filtresi ve `Tümü / Açık / Kapalı / Temizle` seçimi yalnızca o an filtrelenmiş/görünen tahtalara uygulanır.
- Mevcut `static_ui.rs` testlerinin beklediği semboller (`ETAP MYS`, `device-control-modal`, `bulk-wol-btn`) korunur.
- Koyu/Açık tema tercihi `localStorage` (`etap_mys_theme`) üzerinde saklanır; varsayılan tema kılavuzdaki gibi Açık temadır.

## Review Focus

- **Mevcut DOM ID'lerinin kopması (`app.js` null dereference):** `index.html` yeniden yapılandırılırken `app.js` içindeki `dom.*` referanslarından herhangi biri eksik bırakılırsa sayfa açılışında veya etkileşimde JS hatası oluşabilir; tüm `dom.*` referansları eksiksiz eşleşmeli veya null-safe olmalıdır.
- **Arama + grup filtresi birlikte çalışırken seçim düğmeleri:** Kullanıcı arama kutusuna `"10-A"` yazıp `Tümü` veya `Açık` düğmesine bastığında yalnızca görünen filtrelenmiş tahtalar seçilmeli, gizli tahtalar seçilmemelidir.
- **Sınıf Görünümü (`screens`) sekmesinden başka sayfaya geçince önizleme zamanlayıcısının durması:** `screens` dışındaki 5 sayfadan herhangi birine geçildiğinde `stopScreensPreview()` mutlaka çağrılmalıdır.
- **Güç ve Erişim sayfasında VNC butonlarının çoklu veya çevrimdışı seçim davranışı:** Hiç çevrimiçi tahta seçili değilken `VNC ile Bağlan` / `Kilitle ve Bağlan` tıklanırsa sessizce başarısız olmamalı, açıklayıcı uyarı (`showToast`) göstermelidir.
- **Koyu tema kontrastı ve okunabilirlik:** Form alanları, tablolar, rozetler, modallar ve seçili cihaz satırları `[data-theme="dark"]` modunda yeterli kontrasta sahip olmalıdır.

---

### Task 1: `crates/server/web/index.html` — 3 Sütunlu ETAP MYS 2.0 Kabuğu ve 6 Sayfa

**Files:**
- Modify: `crates/server/web/index.html`

**Interfaces:**
- Produces:
  - 3 sütunlu kabuk: `#app-view.app-shell` içinde:
    1. `<aside class="app-sidebar">` — `[data-page="messages|voice|screens|signage|tools|power"]` menü düğmeleri, `#current-user`, `#theme-toggle-btn`, `#logout-btn`.
    2. `<aside class="devices-column">` — `#ws-status`, `#server-ip-pill`, `#boards-online-count`, `#boards-offline-count`, `#boards-total-count`, `#boards-summary` (uyumluluk için), `#board-search-input`, `#board-group-filter`, `#manage-groups-btn`, `#select-all-btn`, `#select-online-btn`, `#select-offline-btn`, `#select-clear-btn`, `#bulk-group-bar`, `#boards-list`.
    3. `<div class="content-column">` — `#page-title`, `#page-subtitle`, `#voice-live-banner`, `#selected-count-badge`, 6 sayfa bölümü (`#page-messages`, `#page-voice`, `#page-screens`, `#page-signage`, `#page-tools`, `#page-power`), alt durum çubuğu `#app-status-bar` (`#app-status-text`).
  - `#page-power` içinde 2 sütunlu kartlar: **Cihaz Kontrolü** (`#bulk-shutdown-btn`, `#bulk-reboot-btn`, `#bulk-lock-btn`), **Wake-on-LAN** (`#bulk-wol-btn`), **VNC Uzaktan Erişim** (`#power-vnc-btn`, `#power-vnc-lock-btn`).
  - Tüm mevcut formlar ve modallar (`#login-view`, `#announcement-form`, `#voice-compose-pane`, `#file-compose-pane`, `#screens-grid`, `#signage-view` içeriği, tüm `#*-modal` pencereleri) korunur.

- [ ] **Step 1: `crates/server/web/index.html` dosyasını 3 sütunlu ETAP MYS 2.0 yapısına geçir**

Yukarıdaki Interfaces bölümündeki tüm ID'leri ve mevcut form/modal ID'lerini koruyarak `#app-view` yapısını 3 sütunlu iskelete dönüştür.

- [ ] **Step 2: HTML yapısal bütünlüğünü ve mevcut testleri kontrol et**

Run: `cargo test -p server --test static_ui`
Expected: PASS (4/4 test geçer; `ETAP MYS`, `device-control-modal`, `bulk-wol-btn` mevcut).

- [ ] **Step 3: Commit**

```bash
git add crates/server/web/index.html
git commit -m "feat(web): restructure index.html into ETAP MYS 2.0 3-column layout"
```

---

### Task 2: `crates/server/web/styles.css` — ETAP MYS 2.0 Görsel Dili, 3 Sütun ve Koyu Tema

**Files:**
- Modify: `crates/server/web/styles.css`

**Interfaces:**
- Consumes: Task 1'deki HTML sınıf ve ID yapısı (`.app-shell`, `.app-sidebar`, `.devices-column`, `.content-column`, `.sidebar-nav`, `.sidebar-nav-btn`, `.device-search-row`, `.board-item`, `.content-header`, `.power-grid`, `.power-card`, `.status-bar`, `[data-theme="dark"]`).

- [ ] **Step 1: `crates/server/web/styles.css` içine 3 sütunlu kabuk, kılavuz renk/kart sistemi, cihaz satırı ve koyu tema stillerini uygula**

Uygulama kuralları:
- `:root` açık tema değişkenleri (kılavuzdaki beyaz paneller `#ffffff`, soğuk gri tuval `#f3f6fb`, birincil mavi `#2563eb`, seçili satır `#eff6ff` / `#93c5fd`, yeşil `#16a34a`, kırmızı `#dc2626`, turuncu `#d97706`) ve `[data-theme="dark"]` koyu tema değişkenleri.
- `.app-shell`: `display: grid; grid-template-columns: 204px 300px minmax(0, 1fr); height: 100vh; overflow: hidden;`
- `.app-sidebar`: üstte logo/başlık, ortada kaydırılabilir gruplu menü (`İLETİŞİM`, `İŞLEMLER`), altta sabit kullanıcı/tema/çıkış alanı.
- `.devices-column`: dikey flex, üstte bağlantı rozeti + CİHAZLAR sayacı + arama + grup + seçim düğmeleri sabit, `#boards-list` esnek dikey kaydırmalı.
- `.board-item`: kılavuz Şekil 5.2 düzeni — solda durum noktası, ortada 2 satır (kalın sınıf adı + `IP · Grup`), sağda durum/kullanıcı rozeti; hover/seçiliyken rozet yerine/yanına kompakt satır düğmeleri (VNC, düzenle, kaldır).
- `.content-column`: dikey flex, üstte `.content-header` sabit, ortada `.content-body` kaydırılabilir, en altta `.status-bar` sabit (`28px`).
- `.power-grid`: 2 sütunlu kart ızgarası (`grid-template-columns: repeat(2, minmax(0, 1fr))`), renkli büyük eylem butonları (Kırmızı Kapat, Mavi Yeniden Başlat, Yeşil Uyandır, Mavi VNC ile Bağlan, Turuncu Kilitle ve Bağlan).
- Responsive: `<= 1120px` orta sütun `260px`, `<= 860px` tek sütunlu kaydırılabilir akış.

- [ ] **Step 2: CSS dosyasının sunulduğunu doğrula**

Run: `cargo test -p server --test static_ui`
Expected: PASS.

- [ ] **Step 3: Commit**

```bash
git add crates/server/web/styles.css
git commit -m "feat(web): style 3-column ETAP MYS 2.0 layout, device rows and dark theme"
```

---

### Task 3: `crates/server/web/app.js` — 6 Sayfalı Navigasyon, Cihaz Arama, Koyu Tema ve Güç/VNC

**Files:**
- Modify: `crates/server/web/app.js`

**Interfaces:**
- Consumes: Task 1'deki tüm DOM ID'leri (`[data-page]`, `#board-search-input`, `#select-offline-btn`, `#theme-toggle-btn`, `#page-title`, `#page-subtitle`, `#app-status-text`, `#power-vnc-btn`, `#power-vnc-lock-btn`, `#boards-online-count`, `#boards-offline-count`, `#boards-total-count`).
- Produces:
  - `switchPage(page)` (6 sayfa: `messages`, `voice`, `screens`, `signage`, `tools`, `power`)
  - `setTheme(theme)` / `initTheme()` (`localStorage` `etap_mys_theme`)
  - `setStatusText(text)` (alt durum çubuğu güncellemesi)
  - `getFilteredBoards(filterValue, searchQuery)` (grup + canlı metin araması)

- [ ] **Step 1: `app.js` içindeki DOM referanslarını, `switchPage`, cihaz arama, kapalı seçim, tema geçişi, yeni cihaz satırı render'ı ve Güç/VNC butonlarını uygula**

Yapılacaklar:
- `state` içine `activePage: "messages"`, `boardSearchQuery: ""`, `theme: "light"` ekle.
- `dom` haritasını yeni ID'lerle güncelle; kaldırılan eski üst sekme referanslarına güvenli fallback ver.
- `PAGE_META` nesnesi ile her sayfa için başlık ve alt başlık tanımla (`messages`, `voice`, `screens`, `signage`, `tools`, `power`).
- `switchPage(page)`:
  - Aktif menü düğmesini ve yalnızca ilgili `#page-<name>` görünümünü aktif et.
  - `#page-title` ve `#page-subtitle` metinlerini güncelle.
  - `screens` açıldığında `renderScreensGrid()` + `updateScreensToggleUi()`; diğer sayfalara geçildiğinde `stopScreensPreview()`.
  - `signage` açıldığında `syncSignageTargetSelects()` + `loadSignageOverview()`.
  - `voice` açıldığında mikrofon listesi henüz yüklenmemişse `refreshMicrophones()`.
- `getFilteredBoards`: grup filtresi + `state.boardSearchQuery` (sınıf adı, IP, aktif öğretmen, grup adında Türkçe küçük harf duyarsız arama).
- `select-all-btn`, `select-online-btn`, `select-offline-btn`, `select-clear-btn` yalnızca o an filtrelenmiş/görünen tahtalar üzerinde çalışır.
- `renderBoards()`: kılavuz Şekil 5.2 tasarımına uygun satır oluştur (`status-dot`, üst satırda `board.name`, alt satırda `IP · Grup`, sağda kullanıcı/`açık`/`kapalı` rozeti, hover/seçili aksiyon düğmeleri) ve `#boards-online-count`, `#boards-offline-count`, `#boards-total-count`, `#selected-count-badge` (`N cihaz seçili`) değerlerini güncelle.
- `#power-vnc-btn` ve `#power-vnc-lock-btn`: seçili ilk çevrimiçi tahtaya `openVncTab(board, false/true)` ile bağlanır; yoksa `showToast("VNC için önce çevrimiçi bir tahta seçin.", "error")` gösterir.
- `initTheme()` / `toggleTheme()`: `document.documentElement.dataset.theme` ayarlar, `#theme-toggle-btn` metnini (`🌙 Koyu temaya geç` / `☀️ Açık temaya geç`) günceller.
- `showToast` çağrıldığında aynı zamanda `setStatusText(message)` ile alt durum çubuğunu günceller.

- [ ] **Step 2: JavaScript sözdizimi ve ID tutarlılığını doğrula**

Run: `node --check crates/server/web/app.js`
Expected: Çıkış kodu 0, sıfır hata.

- [ ] **Step 3: Commit**

```bash
git add crates/server/web/app.js
git commit -m "feat(web): wire 6-page navigation, device search, dark theme and power VNC controls"
```

---

### Task 4: `crates/server/tests/static_ui.rs` Güncellemesi ve Tam Doğrulama

**Files:**
- Modify: `crates/server/tests/static_ui.rs`

- [ ] **Step 1: `static_ui.rs` içine yeni 3 sütunlu yerleşim ve 6 sayfa ID doğrulamalarını ekle**

`test_embedded_web_ui_assets_served` (veya yeni test fonksiyonu `test_three_column_layout_markers_present`) içinde `GET /` HTML çıktısının `app-sidebar`, `devices-column`, `board-search-input`, `theme-toggle-btn`, `page-messages`, `page-power`, `power-vnc-btn` içerdiğini doğrula.

- [ ] **Step 2: Tüm workspace testlerini ve JS kontrolünü çalıştır**

Run: `node --check crates/server/web/app.js && cargo test --workspace`
Expected: Tüm unit ve entegrasyon testleri PASS.

- [ ] **Step 3: Commit**

```bash
git add crates/server/tests/static_ui.rs
git commit -m "test(server): verify 3-column web UI layout markers in static_ui"
```
