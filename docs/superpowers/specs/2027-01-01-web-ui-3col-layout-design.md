# Web Yönetim Paneli 3 Sütunlu Ekran Yerleşimi Tasarımı (ETAP MYS 2.0)

## Amaç
ETAP MYS web yönetim panelini (`crates/server/web/`) ETAP MYS 2.0 Kullanım Kılavuzu'ndaki 3 sütunlu ekran yerleşimine (Sol Menü + Orta Sabit Cihaz Listesi + Sağ Sayfa İçeriği) taşıyarak, tüm sayfalarda aynı cihaz seçimi üzerinden hızlı, tutarlı ve modern bir yönetim deneyimi sunmak.

## Kapsam ve Hedefler
- **Kapsam:** Yalnızca web arayüzü dosyaları (`crates/server/web/index.html`, `crates/server/web/styles.css`, `crates/server/web/app.js`) ve mevcut statik UI testleri (`crates/server/tests/static_ui.rs`).
- **Hedefler:**
  - Kılavuzdaki 3 sütunlu masaüstü yerleşiminin birebir uygulanması:
    1. **Sol Kenar Menüsü (`200 px`):** Logo/başlık, yalnızca çalışan 6 sayfayı içeren gruplu dikey menü, altta kullanıcı/oturum bilgisi, **Açık / Koyu tema** geçişi ve Çıkış.
    2. **Orta Sabit Cihaz Listesi (`295 px`):** Tüm sayfalarda görünür kalır. Üstte bağlantı & sunucu IP rozeti, çevrimiçi/kapalı noktalı sayacı (`● açık  ● kapalı / toplam`), canlı **arama kutusu** (`IP, sınıf, kullanıcı`), grup seçici + Gruplar düğmesi, `Tümü / Açık / Kapalı / Temizle` hızlı seçim düğmeleri, toplu gruba ata barı ve satır içi rozet/düzenle/kaldır/VNC düğmeleri.
    3. **Sağ Ana İçerik Alanı (`1fr`):** Sabit sayfa başlığı şeridi (sayfa adı + açıklama + sağda `N cihaz seçili` rozeti + canlı anons bandı), ortada kaydırılabilir kart içerikleri, en altta ince durum çubuğu (`Hazır` / son işlem özeti).
  - Mevcut tüm arka uç özelliklerinin, modal pencerelerinin ve WebSocket canlı güncellemelerinin eksiksiz korunması.
  - Tablet/dar ekranlarda (`<= 1024 px`) sol menü ve cihaz listesinin taşmadan katlanabilir/responsive davranması.
- **Hedef Dışı:** Arka uç API'leri, WebSocket protokolü, veritabanı şeması veya kılavuzda yer alıp henüz arka ucu olmayan sayfalar (Kullanıcılar, PIN, Paket Yükle/Kaldır, Haftalık Program, Komut, Kullanım Raporları, Sistem Durumu, Acil Durum).

## Değerlendirilen Yaklaşımlar
1. **3 sütunlu yerleşim + yalnızca çalışan 6 sayfa (Seçilen):** Sol menüde sadece aktif çalışan 6 sayfa yer alır; kafa karıştıran pasif öğeler olmaz, tüm mevcut işlevler temiz sayfalara ayrılır.
2. **Kılavuzdaki tam menü ("Yakında" yer tutuculu):** Arka ucu olmayan 8+ pasif öğe oluşturacağı ve günlük kullanımı kalabalıklaştıracağı için elendi.

## Sayfa Yapısı (Sol Menü)
| Grup | Sayfa | İçerik |
|------|-------|--------|
| **İLETİŞİM** | **Mesajlar** | Üstte Yeni Duyuru formu, altta Gönderilen Duyurular ve Canlı Cevap Tablosu (Kılavuz Şekil 10.1 düzeni) |
| **İLETİŞİM** | **Sesli Anons** | Canlı Mikrofon Anonsu + Ses Kaydı Oluştur ve Gönder |
| **İŞLEMLER** | **Sınıf Görünümü** | Canlı Ekran Önizleme ızgarası (Kılavuz Şekil 7.1 düzeni; orta listedeki grup filtresiyle uyumlu) |
| **İŞLEMLER** | **Duyuru Panosu** | Kilit Ekranı Panosu, Teneffüs Panosu & Çizelge, Kayan Duyuru Bandı |
| **İŞLEMLER** | **Araçlar** | Masaüstüne Dosya Gönderimi kartı ve aktarım sonuç listesi |
| **İŞLEMLER** | **Güç ve Erişim** | 2 sütunlu kart düzeni (Kılavuz Şekil 6.1): **Cihaz Kontrolü** (Kapat, Yeniden Başlat, Oturumu Kilitle), **Wake-on-LAN** (Seçili Cihazları Uyandır), **VNC Uzaktan Erişim** (Seçili Tahtaya VNC ile Bağlan) |

## Görsel Tasarım ve Etkileşim Detayları
- **Renk Paleti (Açık Tema — Varsayılan):** Kılavuzdaki gibi temiz beyaz yan paneller (`#ffffff`), hafif soğuk gri çalışma tuvali (`#f3f6fb`), kurumsal mavi vurgu (`#2563eb`), yumuşak seçili satır vurgusu (`#eff6ff` + `#93c5fd` kenarlık), yeşil çevrimiçi (`#16a34a`) ve kırmızı kapalı (`#dc2626`) göstergeler.
- **Koyu Tema:** Sol menü altındaki `Koyu temaya geç` / `Açık temaya geç` düğmesiyle değişir; tercih `localStorage`'da (`etap_mys_theme`) saklanır.
- **Orta Cihaz Listesi Satırları:** Açık tahtalar üstte, kapalılar altta. Üst satırda sınıf adı, alt satırda `IP · Grup`. Sağda durum/kullanıcı rozeti; fare satırın üzerindeyken veya seçiliyken düzenle (kalem), kaldır (çöp kutusu) ve çevrimiçiyse VNC düğmesi görünür.
- **Arama ve Seçim:** Arama kutusu sınıf adı, IP, aktif öğretmen ve grup adında anlık süzme yapar. `Tümü`, `Açık`, `Kapalı` düğmeleri yalnızca o an filtrelenmiş/görünen tahtalar üzerinde çalışır.
- **Sağ Üst Rozet ve Durum Çubuğu:** Seçili tahta sayısı değiştiğinde sağ üstteki `N cihaz seçili` rozeti anında güncellenir; gönderim/güç/WoL işlemlerinde en alttaki durum çubuğu kısa özet gösterir.

## Doğrulama Planı
- `cargo test --workspace` (özellikle `crates/server/tests/static_ui.rs` içinde `ETAP MYS`, `device-control-modal`, `bulk-wol-btn` ve yeni 3 sütunlu kabuk kontrolleri).
- JavaScript sözdizimi kontrolü (`node --check crates/server/web/app.js`).
- Canlı tarayıcıda / geliştirme sunucusunda 6 sayfanın, cihaz aramanın, seçimin ve açık/koyu tema geçişinin görsel doğrulaması.
