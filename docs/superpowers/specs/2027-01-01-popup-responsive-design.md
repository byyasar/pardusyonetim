# Duyuru Penceresi Yeniden Tasarımı (Responsive & Okunabilirlik)

## Amaç
ETAP MYS duyuru penceresinin (`crates/popup`), kısa uyarılardan 1000 karakterlik uzun resmi duyurulara kadar tüm mesajları küçük monitörlerden (1024×768, 1366×768) 1080p/4K akıllı tahtalara kadar her ekranda kesilmeden, rahatça okunabilir şekilde göstermesi.

## Kapsam ve Hedefler
- **Kapsam:** Hem Pardus/Linux (`crates/popup/src/main.rs` — `egui`) hem Windows (`crates/popup/src/win32_ui.rs` — Win32 Native) duyuru pencereleri.
- **Hedefler:**
  - Uzun duyuruların (~900–1000 karakter) ortalama bir ekranda mümkün olduğunca tek bakışta okunabilmesi; ekran küçükse kesilmeden temiz tek bir kaydırma alanıyla okunabilmesi.
  - Üst başlık, alt aksiyon butonları (Tamam / Evet-Hayır / Hızlı Cevap + Serbest Metin) ve geri sayım çubuğunun her zaman görünür ve sabit kalması.
  - Windows tarafında şu an hiç olmayan kaydırma ve dinamik boyutlandırma desteğinin eklenmesi.
  - Pencere boyutunun ekran çözünürlüğüne göre güvenli sınırlar içinde otomatik ölçeklenmesi ve ortalanması.
- **Hedef Dışı:** Sunucu API'si, protokol (`MAX_ANNOUNCEMENT_CHARS = 1000`), duyuru kuyruğu veya sesli bildirim davranışını değiştirmek.

## Değerlendirilen Yaklaşımlar
1. **Ekrana ve metne uyarlanan ferah pencere (Seçilen):** Ekran boyutuna orantılı pencere + metin uzunluğuna göre kademeli yazı boyutu + gerektiğinde tek dikey kaydırma alanı. Hem kısa mesajlarda vurgu hem uzun mesajlarda tek bakışta okunabilirlik sağlar.
2. **Sabit büyük font + kaydırma odaklı:** Her zaman iri yazı kullanır; uzun duyurularda sürekli kaydırma gerektirdiği ve tek bakışta kavramayı zorlaştırdığı için elendi.

## Tasarım Özeti

### 1. Ortak Yerleşim Hesaplayıcı (`crates/popup/src/layout.rs`)
Platformdan bağımsız, birim testli bir `compute_layout(input, screen_size)` modülü:
- **Pencere Genişliği:** Ekran genişliğinin ~%68–%74'ü; okuma ergonomisi için en fazla `960 px`, küçük ekranlarda ekranın en fazla %92'si (en az `480 px`). Kısa mesajlarda gereksiz boşluk olmaması için daha kompakt (`640–720 px`), uzun mesajlarda daha geniş (`780–960 px`).
- **Pencere Yüksekliği:** Metin uzunluğu, satır sonu sayısı ve yanıt türüne (`AckOnly`, `YesNo`, `FreeText` + hızlı cevap sayısı) göre gereken yükseklik hesaplanır; ekran yüksekliğinin en fazla %85'i (küçük ekranlarda %90'ı) ile sınırlandırılır.
- **Uyarlanabilir Yazı Boyutu (Tipografi):**
  - `<= 140` karakter: `26 pt` (kısa, çarpıcı duyuru)
  - `141..=360` karakter: `22 pt`
  - `361..=700` karakter: `19.5 pt`
  - `> 700` karakter (ör. 915–1000 karakterlik sınav duyurusu): `18 pt` (küçük ekranlarda `16.5 pt`'ye kadar esner)
  - Satır aralığı rahat okuma için ferah (`~1.4×`), kart içi boşluk `20–24 px`.

### 2. Üç Bölgeli Sabit İskelet (Üst / Esnek Orta / Sabit Alt)
- **Üst Panel (Sabit):** Vurgu rengi bandı (normal `#185A9D`, önemli `#D93824`), varsa `⚠ ÖNEMLİ` rozeti, başlık ve dokunmatik dostu kapatma (`✕`) düğmesi.
- **Orta Alan (Esnek Mesaj Kartı):** Yalnızca bu alan esner. İç içe çift kaydırma alanı kaldırılır; metin karta sığmazsa yalnızca mesaj kartı içinde tek, akıcı bir dikey kaydırma çubuğu çıkar.
- **Alt Panel (Sabit):** Aksiyon alanı (`Tamam, okudum` / `Evet-Hayır` / `Hızlı Cevaplar + Metin Kutusu + Gönder`) ve en altta geri sayım çubuğu + kalan süre metni.

### 3. Platform Uygulamaları
- **Pardus / Linux (`main.rs` — `egui`):**
  - `TopBottomPanel::top` (başlık) + `TopBottomPanel::bottom` (aksiyonlar + geri sayım) + `CentralPanel` (esnek mesaj kartı + tek `ScrollArea`).
  - İlk karede `monitor_size` okunarak pencere boyutu ve merkez konumu gerçek monitöre göre otomatik ayarlanır; pencere kullanıcı tarafından yeniden boyutlandırılabilir.
- **Windows (`win32_ui.rs` — Win32 Native):**
  - Çalışma alanı (`SPI_GETWORKAREA` / `GetSystemMetrics`) üzerinden `compute_layout` ile pencere boyutu ve merkezi hesaplanır.
  - Mesaj alanı `DrawTextW` ile sabit çizim yerine salt-okunur çok satırlı `EDIT` kontrolü (`ES_MULTILINE | ES_READONLY | WS_VSCROLL`) ile beyaz kart içinde gösterilir; `DrawTextW(..., DT_CALCRECT)` ile metin sığıyorsa kaydırma çubuğu gizlenir, taşıyorsa otomatik aktif olur.
  - `WM_SIZE` desteği ile pencere boyutu değiştiğinde tüm kontroller temizce yeniden konumlandırılır.

## Doğrulama Planı
- `crates/popup/src/layout.rs` için küçük (1024×768, 1366×768), standart (1920×1080) ve büyük (3840×2160) ekranlarda kısa ve ~915–1000 karakterlik mesajlar + tüm `ReplyType` kombinasyonları için birim testleri.
- `cargo test -p popup` ve tüm workspace testlerinin çalıştırılması.
- Örnek ~915 karakterlik mesajla yerel ortamda pencere önizleme/derleme kontrolü.
