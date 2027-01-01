# Duyuru Penceresi Yeniden Tasarımı Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ETAP MYS duyuru penceresini (`crates/popup`) kısa uyarılardan 1000 karakterlik uzun duyurulara kadar tüm ekran boyutlarında kesilmeden ve rahatça okunabilir hale getirmek.

**Architecture:** Platform-bağımsız bir yerleşim hesaplayıcı (`crates/popup/src/layout.rs`) ekran boyutu, metin uzunluğu/satır sonları ve yanıt türüne göre pencere boyutları ile uyarlanabilir tipografi ölçeğini üretir. Hem Pardus/Linux (`main.rs` — `egui`) hem Windows (`win32_ui.rs` — Win32 Native) bu modülü tüketerek sabit üst başlık, esnek tek-kaydırmalı orta mesaj kartı ve sabit alt aksiyon/geri sayım iskeletini uygular.

**Tech Stack:** Rust, `eframe`/`egui` 0.31 (Linux/macOS), `windows-sys` 0.59 (Windows), `protocol` crate.

**Spec:** [2027-01-01-popup-responsive-design.md](file:///Users/ysrmacbook/Desktop/pardusyonetim/docs/superpowers/specs/2027-01-01-popup-responsive-design.md)

## Global Constraints

- Protokol, sunucu API'si, `MAX_ANNOUNCEMENT_CHARS = 1000`, duyuru kuyruğu ve sesli bildirim davranışı değişmez.
- Hem Pardus/Linux (`crates/popup/src/main.rs`) hem Windows (`crates/popup/src/win32_ui.rs`) güncellenir.
- Üst başlık, aksiyon butonları ve geri sayım çubuğu her zaman sabit ve görünür kalır; iç içe çift kaydırma alanı kullanılmaz.
- Pencere genişliği okuma ergonomisi için en fazla `960 px`, küçük ekranlarda ekran genişliğinin en fazla %92'si (en az `480 px`); yükseklik ekran yüksekliğinin en fazla %85'i (küçük ekranlarda %90'ı) ile sınırlanır.
- Uyarlanabilir gövde yazı boyutu: `<= 140` karakter `26 pt`, `141..=360` karakter `22 pt`, `361..=700` karakter `19.5 pt`, `> 700` karakter `18 pt` (küçük ekranlarda `16.5 pt`'ye kadar esner).
- Mevcut `PopupState` ve `stdin`/`stdout` JSON sözleşmesi (`PopupInput` / `PopupOutput`) korunur.

## Review Focus

- **0 veya anormal küçük ekran boyutu bildirilmesi (ör. headless/WM geç dönmesi `0×0` veya `320×240`):** `compute_layout` paniklememeli ve pencere boyutunu güvenli minimum/varsayılan sınırlar içinde (asla ekranı taşmayan veya negatif olmayan değerlerle) döndürmelidir.
- **Sadece `\n` içeren uzun çok paragraflı metinlerin Windows `EDIT` kontrolünde tek satıra yapışması:** Win32 çok satırlı `EDIT` kontrolü `\r\n` bekler; `\n` satır sonları `\r\n`'ye normalize edilmelidir (mevcut `\r\n` çiftlenmeden).
- **Kısa ekranda (`1024×768` / `1280×720`) 1000 karakterlik metin + `FreeText` + 6 hızlı cevap kombinasyonu:** Mesaj alanı sıfır veya negatif yüksekliğe düşmemeli, en az `120 px` okunabilir kaydırma alanı korunmalıdır.
- **Çok uzun boşluksuz tek kelime / URL veya 1000 karakterlik Türkçe metin (UTF-8 çok baytlı karakterler):** Karakter sayımı `chars().count()` ile yapılmalı (byte uzunluğu değil) ve satır kaydırma taşmamalıdır.
- **İlk karede monitör boyutu geldiğinde pencere yeniden boyutlandırma döngüsü:** `egui` içinde `monitor_size` uygulandıktan sonra tekrar tekrar `InnerSize`/`OuterPosition` gönderilmemeli, kullanıcının pencereyi sürüklemesine veya yeniden boyutlandırmasına engel olunmamalıdır.

---

### Task 1: Platform-bağımsız `layout.rs` Yerleşim ve Tipografi Hesaplayıcısı

**Files:**
- Create: `crates/popup/src/layout.rs`
- Modify: `crates/popup/src/main.rs` (`mod layout;` bildirimi)

**Interfaces:**
- Consumes: `protocol::{PopupInput, ReplyType}`
- Produces:
  - `pub struct ScreenSize { pub width: f32, pub height: f32 }`
  - `pub struct PopupLayoutSpec { pub window_w: f32, pub window_h: f32, pub min_w: f32, pub min_h: f32, pub body_font_size: f32, pub body_line_height: f32, pub header_font_size: f32, pub button_font_size: f32, pub meta_font_size: f32, pub estimated_body_height: f32, pub needs_scroll: bool }`
  - `pub fn compute_layout(input: &PopupInput, screen: ScreenSize) -> PopupLayoutSpec`
  - `pub fn normalize_crlf(text: &str) -> String` (Windows `EDIT` satır sonu dönüşümü için, tüm platformlarda test edilebilir)

- [ ] **Step 1: `crates/popup/src/layout.rs` içinde failing testleri yaz**

Aşağıdaki testleri `crates/popup/src/layout.rs` altındaki `#[cfg(test)] mod tests` içine ekle ve `main.rs`'ye `mod layout;` bildirimi koy:
- `test_short_message_uses_large_font_and_compact_window`: 50 karakter, `1920×1080`, `AckOnly` -> `body_font_size == 26.0`, `window_w` `640.0..=760.0`, `needs_scroll == false`.
- `test_example_915_char_message_readable_across_screens`: Kullanıcının ~915 karakterlik örnek sınav duyurusu için `1024×768`, `1366×768`, `1920×1080`, `3840×2160` ekranlarda:
  - `window_w <= 960.0` ve `window_w <= screen.width * 0.92`
  - `window_h <= screen.height * 0.90` (1080p ve üstünde `<= screen.height * 0.85`)
  - `body_font_size` küçük ekranda `16.5..=18.0`, büyük ekranda `18.0`
  - `1920×1080` ve `3840×2160` üzerinde `needs_scroll == false` (tek bakışta sığar).
- `test_small_screen_freetext_six_quick_replies_preserves_body_space`: `1024×768`, 1000 karakterlik UTF-8 (`ğ`) metin, `FreeText`, 6 hızlı cevap -> `window_h <= 768.0 * 0.90`, `needs_scroll == true`, hesaplanan gövde alanı `>= 120.0`.
- `test_zero_or_tiny_screen_size_is_safe`: `0×0` ve `320×240` ekranlarda paniklemez, `window_w >= 300.0`, `window_h >= 220.0`.
- `test_typography_tiers_use_unicode_char_count`: `140` (`26.0`), `141` (`22.0`), `360` (`22.0`), `361` (`19.5`), `700` (`19.5`), `701` (`18.0`) — Türkçe `ş` karakteriyle.
- `test_normalize_crlf_handles_mixed_line_endings`: `"a\nb\r\nc\rd"` -> `"a\r\nb\r\nc\r\nd"`.

- [ ] **Step 2: Testlerin derleme hatası / fail verdiğini doğrula**

Run: `cargo test -p popup layout`
Expected: FAIL (`compute_layout` / `normalize_crlf` henüz uygulanmadı).

- [ ] **Step 3: `compute_layout` ve `normalize_crlf` fonksiyonlarını `crates/popup/src/layout.rs` içine uygula**

Uygulama kuralları:
- Ekran `width <= 0.0 || height <= 0.0` ise güvenli varsayılan `1366.0 × 768.0` kullan; çok küçük pozitif değerlerde alt sınır kırpması uygula.
- `char_count = input.body.chars().count()`.
- Yazı boyutu kademeleri: `<= 140 => 26.0`, `<= 360 => 22.0`, `<= 700 => 19.5`, `> 700 => if screen.height <= 800.0 { 16.5 } else { 18.0 }`.
- `body_line_height = (body_font_size * 1.42).round()`.
- Hedef pencere genişliği: kısa (`<= 140`) `680.0`, orta (`<= 360`) `760.0`, uzun (`<= 700`) `860.0`, çok uzun (`> 700`) `940.0`; `screen.width * 0.72` (küçük ekranlarda `screen.width * 0.92`) ve üst sınır `960.0` ile kıstır; alt sınır `480.0_f32.min(screen.width * 0.95)`.
- Satır sayısı tahmini: metni `\n` ile böl, her paragraf için `avg_char_w = body_font_size * 0.54` ve iç kart genişliği `inner_w = (window_w - 84.0).max(200.0)` kullanarak `chars_per_line = (inner_w / avg_char_w).floor().max(12.0)` ile sarılan satır sayısını topla (boş satır = 1 satır, paragraf arası +0.35 satır pay).
- Sabit dikey krom yüksekliği: üst başlık (`76.0`) + alt aksiyon alanı (`AckOnly`/`YesNo`: `76.0`, `FreeText`: `72.0` + hızlı cevap satırları `rows * 52.0`) + geri sayım (`48.0`) + dış/iç boşluklar (`68.0`).
- `max_window_h = if screen.height <= 800.0 { screen.height * 0.90 } else { screen.height * 0.85 }`.
- `desired_h = chrome_h + estimated_body_height.max(120.0)`; `window_h = desired_h.min(max_window_h).max(min_h)`; `needs_scroll = desired_h > max_window_h`.

- [ ] **Step 4: Testlerin geçtiğini doğrula**

Run: `cargo test -p popup`
Expected: Tüm `layout` ve `state` testleri PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/popup/src/layout.rs crates/popup/src/main.rs
git commit -m "feat(popup): add responsive layout and adaptive typography calculator"
```

---

### Task 2: Pardus / Linux `egui` Duyuru Penceresi Yeniden Tasarımı

**Files:**
- Modify: `crates/popup/src/main.rs`

**Interfaces:**
- Consumes: `crate::layout::{compute_layout, PopupLayoutSpec, ScreenSize}`
- Produces: Güncellenmiş `run_egui_popup` ve `PopupApp` (monitör boyutuna otomatik uyum, 3 bölgeli sabit iskelet, uyarlanabilir tipografi, `LayoutJob` ile `1.42×` satır yüksekliği).

- [ ] **Step 1: `PopupApp` ve `run_egui_popup` tasarımını `crates/popup/src/main.rs` içinde güncelle**

Yapılacaklar:
- `run_egui_popup` başlangıcında varsayılan ekran boyutu (`ScreenSize { width: 1366.0, height: 768.0 }`) ile `compute_layout(&input, default_screen)` çağırarak başlangıç `with_inner_size([spec.window_w, spec.window_h])`, `with_min_inner_size([spec.min_w, spec.min_h])` ve `with_resizable(true)` ayarla.
- `PopupApp` içine `layout: PopupLayoutSpec` ve `fitted_to_monitor: bool` alanları ekle.
- `update` içinde `!self.fitted_to_monitor` iken `ctx.input(|i| i.viewport().monitor_size)` okunursa:
  - `self.layout = compute_layout(self.state.input(), ScreenSize { width: m.x, height: m.y })` hesapla.
  - `ViewportCommand::InnerSize(Vec2::new(self.layout.window_w, self.layout.window_h))` gönder.
  - `ViewportCommand::OuterPosition(egui::pos2(((m.x - self.layout.window_w) * 0.5).max(0.0), ((m.y - self.layout.window_h) * 0.5).max(0.0)))` gönder.
  - `self.fitted_to_monitor = true;` işaretle (tek seferlik, kullanıcının sonraki sürükleme/boyutlandırmasını ezmez).
- Panel mimarisini 3 sabit bölgeye ayır:
  1. `TopBottomPanel::top("popup_header")`: Başlık şeridi, `⚠ ÖNEMLİ` rozeti (varsa), başlık metni ve dokunmatik dostu `✕` kapatma düğmesi.
  2. `TopBottomPanel::bottom("popup_footer")`: Önce aksiyon butonları (`render_actions`), altında ince ayırıcı ve geri sayım çubuğu (`render_footer`).
  3. `CentralPanel::default()`: Kalan tüm dikey alanı kaplayan beyaz mesaj kartı (`Frame`), içinde yalnızca tek bir `ScrollArea::vertical().auto_shrink([false, false])`.
- Mesaj metnini `egui::text::LayoutJob` ile çiz; `TextFormat { font_id: FontId::proportional(self.layout.body_font_size), color: COLOR_TEXT, line_height: Some(self.layout.body_line_height), .. }` kullanarak gerçek ferah satır aralığı uygula ve paragrafları (`\n`) koru.
- İç içe ikinci `ScrollArea` ve sabit `body_max_height = 150.0` sınırını tamamen kaldır.

- [ ] **Step 2: Derleme ve testleri çalıştır**

Run: `cargo test -p popup && cargo build -p popup`
Expected: Uyarı olmadan temiz derleme ve tüm testler PASS.

- [ ] **Step 3: Commit**

```bash
git add crates/popup/src/main.rs
git commit -m "feat(popup): redesign egui announcement window for responsive readability"
```

---

### Task 3: Windows Win32 Native Duyuru Penceresi Yeniden Tasarımı

**Files:**
- Modify: `crates/popup/src/win32_ui.rs`
- Modify: `crates/popup/Cargo.toml` (gerekirse yalnızca `Win32_UI_Controls` ekle; yoksa değiştirme)

**Interfaces:**
- Consumes: `crate::layout::{compute_layout, normalize_crlf, PopupLayoutSpec, ScreenSize}`
- Produces: Yeniden boyutlandırılabilir, kaydırılabilir salt-okunur mesaj alanlı, çalışma alanına göre ölçeklenen `run_windows_popup`.

- [ ] **Step 1: `crates/popup/src/win32_ui.rs` içinde ekran çalışma alanı ve `compute_layout` entegrasyonu**

Yapılacaklar:
- `SystemParametersInfoW(SPI_GETWORKAREA, ...)` ile görev çubuğu hariç çalışma alanını (`work_rc`) oku; başarısız olursa `SM_CXSCREEN`/`SM_CYSCREEN` değerine düş.
- `compute_layout(&input, ScreenSize { width, height })` ile başlangıç `win_w`, `win_h`, `min_w`, `min_h` ve uyarlanabilir font boyutlarını (`body_font_size`, `header_font_size`, `button_font_size`, `meta_font_size`) al.
- Pencere stilini `WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_VISIBLE` yap ve çalışma alanının ortasına konumlandır.
- `WinPopupData` içine `body_edit_hwnd: HWND`, `bg_white_brush: HBRUSH`, `layout: PopupLayoutSpec`, `close_btn_hwnd`, `action_hwnds` (yeniden konumlandırma için) ekle; `Drop` içinde `bg_white_brush` kaynağını `DeleteObject` ile temizle.

- [ ] **Step 2: Salt-okunur kaydırılabilir mesaj kontrolü (`EDIT`) ve `WM_SIZE` yerleşimi uygula**

Yapılacaklar:
- Mesaj metnini `normalize_crlf(&input.body)` ile dönüştürüp `ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL | WS_VSCROLL | WS_CHILD | WS_VISIBLE` stilinde bir `EDIT` kontrolünde göster (`data.font_body` fontu ile).
- `WM_CTLCOLORSTATIC` mesajında `lparam as HWND == data.body_edit_hwnd` ise `SetTextColor(hdc, rgb(22, 28, 38))`, `SetBkColor(hdc, rgb(255, 255, 255))` ayarlayıp `data.bg_white_brush as LRESULT` döndür (böylece salt-okunur metin alanı gri değil, kartla bütünleşik bembeyaz görünür).
- `layout_controls(hwnd, data)` yardımcı fonksiyonu yaz: `GetClientRect` boyutuna göre kapatma düğmesi, mesaj `EDIT` alanı, aksiyon butonları (`AckOnly` / `YesNo` / `FreeText` + hızlı cevaplar) ve `MoveWindow` ile dinamik yerleştirme yap.
- `WM_SIZE` geldiğinde `layout_controls` çağır ve pencereyi `InvalidateRect(hwnd, null(), 1)` ile yeniden boya.
- `WM_GETMINMAXINFO` mesajında `ptMinTrackSize` değerini `data.layout.min_w` / `data.layout.min_h` olarak sabitle.
- `paint_window` içindeki eski `DrawTextW` gövde çizimini kaldır; yalnızca arka plan, üst başlık şeridi, beyaz mesaj kartı çerçevesi (ince kenarlık) ve alt geri sayım çubuğunu çiz.

- [ ] **Step 3: Tüm testleri ve derlemeyi doğrula**

Run: `cargo test --workspace`
Expected: Tüm workspace testleri PASS.

- [ ] **Step 4: Örnek ~915 karakterlik mesajla derlenen popup ikilisini doğrula (smoke check)**

Run: `cargo build -p popup`
Expected: Sıfır hata ile `target/debug/popup` oluşur.

- [ ] **Step 5: Commit**

```bash
git add crates/popup/src/win32_ui.rs crates/popup/Cargo.toml
git commit -m "feat(popup): redesign win32 announcement window with scrolling and responsive layout"
```
