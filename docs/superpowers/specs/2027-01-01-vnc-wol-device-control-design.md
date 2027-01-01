# ETAP MYS — Yeni Sekmede VNC, Çoklu VLAN Wake-on-LAN ve Cihaz Kontrolü Tasarımı

**Tarih:** 2027-01-01  
**Durum:** Onaylandı  
**Kapsam:** `crates/protocol`, `crates/server`, `crates/agent`, `crates/server/web`, `scripts/build-deb.sh`, `deploy/deb/agent`

---

## 1. Amaç ve Kapsam

ETAP MYS web yönetim paneline üç entegre uzaktan cihaz yönetim özelliği eklenir:

1. **Yeni Sekmede VNC ile Uzaktan Erişim:** Yönetici, çevrimiçi bir tahtaya tek tıkla yeni tarayıcı sekmesinde bağlanıp ekranı görebilir ve klavye/fare ile yönetebilir.
2. **Wake-on-LAN (Çoklu VLAN Röle Destekli):** Yönetici, kapalı olan tekil veya seçili tahtaları ağ üzerinden uyandırabilir. Sunucu ve tahtalar farklı VLAN'larda olabildiğinden, hedef alt ağdaki çevrimiçi bir tahta ajanı WoL rölesi olarak kullanılır.
3. **Cihaz Güç ve Oturum Kontrolü:** Yönetici, tekil veya toplu olarak tahtaları kapatabilir, yeniden başlatabilir, zamanlanmış kapatmayı iptal edebilir, ekranı kilitleyebilir veya aktif oturumu kapatabilir.

### Hedef Dışı (Non-Goals)
- Tahta BIOS/UEFI içinde Wake-on-LAN ayarının uzaktan değiştirilmesi (donanım/BIOS ayarı okul yöneticisi tarafından bir kez açılır).
- Wayland için sıfırdan yerleşik RFB sunucusu yazımı (Pardus ETAP X11 oturumları için `x11vnc` kullanılır).
- Kapat/Yeniden Başlat işlemlerinde ikinci kez yönetici şifresi sorma (panelde onay penceresi + isteğe bağlı geri sayım uyarısı yeterlidir).

---

## 2. Değerlendirilen Yaklaşımlar ve Seçilen Mimari

### VNC Erişim Mimarisi
- **Seçilen (Yaklaşım 1 — Ters WebSocket Tüneli + Harici VNC + Gömülü noVNC):**
  - Tahtada hiçbir port dış ağa açılmaz. Ajan, yalnızca `127.0.0.1` üzerinde dinleyen VNC sunucusuna (Pardus'ta oturum bazlı başlatılan `x11vnc`, Windows'ta yerel `127.0.0.1:5900` veya `VNC_ADDR`) bağlanır ve sunucudaki `/ws/vnc-agent/{session_id}` uç noktasına ters WebSocket tüneli açar.
  - Sunucu, yeni sekmedeki gömülü **noVNC** istemcisinin `/ws/vnc-ui/{session_id}` WebSocket'i ile ajanın `/ws/vnc-agent/{session_id}` WebSocket'ini ham ikili RFB kareleri üzerinden köprüler.
  - **Neden seçildi:** Port/güvenlik duvarı açma gerektirmez, NAT/farklı VLAN arkasında çalışır, `x11vnc` sayesinde akıcıdır ve gömülü noVNC sayesinde internetsiz okul ağında çalışır.
- **Elenen Yaklaşım 2 (Ajan içi gömülü RFB sunucusu):** Sıfır bağımlılık sağlar ama yüksek kod maliyeti ve düşük sıkıştırma/FPS performansı getirir.
- **Elenen Yaklaşım 3 (Doğrudan `tahta_ip:5900` TCP proxy):** Her tahtada 5900 portunun açık olmasını ve kalıcı VNC parola yönetimini gerektirir.

### Wake-on-LAN (Çoklu VLAN) Mimarisi
- **Seçilen (Hibrit Doğrudan + Çevrimiçi Ajan Rölesi):**
  - Her ajan kayıt sırasında aktif varsayılan ağ arayüzünün `mac_address`, `broadcast_ip` ve `subnet_cidr` bilgisini sunucuya bildirir.
  - `POST /api/boards/wol` çağrıldığında:
    1. Sunucu kendi ağından `255.255.255.255:9` ve varsa hedef `broadcast_ip:9` adresine UDP sihirli paket gönderir.
    2. Hedef tahtanın `subnet_cidr` (veya `broadcast_ip`) değeriyle eşleşen çevrimiçi bir başka tahta ajanı varsa, sunucu o ajana `ServerToAgent::SendWol` yollar; röle ajan kendi VLAN'ına yerel UDP broadcast paketi atar ve sonucu `AgentToServer::WolRelayResult` ile bildirir.
    3. Aynı VLAN'da açık röle ajan yoksa panelde kullanıcıya açık durum bilgisi dönülür.

---

## 3. Teknik Tasarım Detayları

### 3.1 Protokol (`crates/protocol`)
- `DeviceControlAction`: `Shutdown`, `Reboot`, `CancelShutdown`, `LockScreen`, `Logout`.
- `AgentToServer::Register`: Geriye dönük uyumluluk için `#[serde(default)]` ile `mac_address: Option<String>`, `broadcast_ip: Option<String>`, `subnet_cidr: Option<String>`.
- Yeni `ServerToAgent` varyantları:
  - `DeviceControl { command_id, action, delay_secs, message }`
  - `SendWol { request_id, target_board_id, mac_address, broadcast_ip }`
  - `StartVnc { session_id, view_only }`
  - `StopVnc { session_id }`
- Yeni `AgentToServer` varyantları:
  - `DeviceControlResult { command_id, action, ok, error }`
  - `WolRelayResult { request_id, target_board_id, ok, error }`
  - `VncError { session_id, error }`
- `BoardSummary`: `#[serde(default)]` ile `mac_address`, `broadcast_ip`, `subnet_cidr`.
- `UiEvent`: `DeviceControlUpdated(DeviceControlStatus)`, `WolResultUpdated(WolDispatchResult)`.
- Yardımcı fonksiyonlar: `normalize_mac_address(raw)` (`AA:BB:CC:DD:EE:FF` biçimine normalize eder) ve `build_wol_magic_packet(mac)` (102 bayt: `6 × 0xFF + 16 × MAC`).

### 3.2 Veritabanı (`0006_device_control_and_wol.sql`)
- `boards` tablosuna `mac_address TEXT`, `broadcast_ip TEXT`, `subnet_cidr TEXT` sütunları ve `idx_boards_subnet_cidr` indeksi eklenir.
- Ajan yeniden kayıt olurken ajan tarafından tespit edilen boş olmayan değerler güncellenir; ajan `None` gönderirse yöneticinin elle girdiği değer korunur (`COALESCE(excluded.mac_address, boards.mac_address)`).

### 3.3 Sunucu Uç Noktaları (`crates/server`)
- `PATCH /api/boards/{id}/network` — Tahtanın MAC adresi, Broadcast IP ve Subnet CIDR bilgisini manuel düzenler.
- `POST /api/boards/wol` — Tekil/toplu Wake-on-LAN gönderir (sunucu + VLAN rölesi).
- `POST /api/boards/control` — Tekil/toplu cihaz kontrol komutu gönderir (`Shutdown`, `Reboot`, `CancelShutdown`, `LockScreen`, `Logout`).
- `POST /api/boards/{id}/vnc/session` — Tek kullanımlık VNC oturumu oluşturur (`session_id`, `url`).
- `GET /ws/vnc-ui/{session_id}` — Yönetici oturum çereziyle doğrulanan tarayıcı (noVNC) WebSocket uç noktası.
- `GET /ws/vnc-agent/{session_id}` — Bearer token ile doğrulanan ajan ters tünel WebSocket uç noktası.

### 3.4 Tahta Ajanı (`crates/agent`)
- `network.rs`: Aktif varsayılan rota arayüzünden MAC, broadcast IP ve subnet CIDR tespiti + yerel UDP port 9 WoL paketi gönderimi.
- `device_control.rs`:
  - Linux (root systemd servisi): `shutdown -h`/`-r` (veya `delay_secs == 0` için `systemctl poweroff`/`reboot`), `shutdown -c`, `loginctl lock-sessions`, `loginctl terminate-user <active_user>`.
  - Windows: `shutdown /s /t <sn>`, `shutdown /r /t <sn>`, `shutdown /a`, `rundll32.exe user32.dll,LockWorkStation`, `shutdown /l`.
- `vnc_tunnel.rs`:
  - Linux: Aktif oturumun `DISPLAY` ve `XAUTHORITY` bilgileriyle boş bir `127.0.0.1` portunda `x11vnc -localhost -nopw -once -rfbport <port> -display <display> -auth <xauth>` başlatır; TCP port hazır olunca `/ws/vnc-agent/{session_id}` ile çift yönlü köprüler; oturum kapanınca `x11vnc` sürecini sonlandırır.
  - Windows: `VNC_ADDR` (varsayılan `127.0.0.1:5900`) adresine TCP bağlanır ve aynı ters tüneli kurar.

### 3.5 Web Paneli ve Yeni Sekme VNC (`crates/server/web`)
- `web/vendor/novnc/`: Gömülü noVNC çekirdek ES modülleri (tamamen çevrimdışı).
- `web/vnc.html`, `web/vnc.js`, `web/vnc.css`: Yeni sekmede açılan VNC istemcisi (Tahta adı, bağlantı durumu, Salt İzleme/Kontrol geçişi, Ekrana Sığdır/1:1, Tam Ekran, Ctrl+Alt+Del, Yeniden Bağlan, Bağlantıyı Kes).
- Ana panel (`index.html`, `app.js`, `styles.css`):
  - Cihaz listesi satırlarında hızlı düğmeler: 🖥️ VNC (yeni sekme), ⚡ Uyandır (WoL), ⏻ Cihaz Kontrolü.
  - Seçili tahtalar için toplu kontrol çubuğu (Uyandır, Kapat, Yeniden Başlat, Kilitle).
  - Kapat/Yeniden Başlat onay ve gecikme modalı (Anında / 15 / 30 / 60 sn + isteğe bağlı uyarı mesajı).
  - Tahta düzenleme modalına MAC adresi ve Broadcast IP alanları.
  - Ekran Önizleme kartlarında ve lightbox penceresinde "Yeni Sekmede VNC" düğmesi.

### 3.6 Paketleme
- `scripts/build-deb.sh`: `.deb` kontrol dosyasına `x11vnc` ve `ethtool` eklenir.
- `deploy/deb/agent/agent.env`: İsteğe bağlı `VNC_ADDR` yapılandırma açıklaması eklenir.
