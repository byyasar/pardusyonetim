# Yeni Sekmede VNC, Çoklu VLAN Wake-on-LAN ve Cihaz Kontrolü Uygulama Planı

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ETAP MYS sunucusu, ajanı ve web paneline yeni sekmede gömülü noVNC ile ters tünelli uzaktan erişim, çoklu VLAN röle destekli Wake-on-LAN ve tekil/toplu cihaz güç/oturum kontrolü eklemek.

**Architecture:** Sunucu (Axum), yönetici oturumundan açılan noVNC WebSocket bağlantısı (`/ws/vnc-ui/{session_id}`) ile tahta ajanının ters WebSocket bağlantısı (`/ws/vnc-agent/{session_id}`) arasında ham RFB ikili köprüsü kurar; tahtada port açılmaz. Ajan kayıt sırasında MAC, subnet CIDR ve broadcast IP bildirir; WoL istekleri hem sunucudan hem hedef VLAN'daki çevrimiçi bir röle ajan üzerinden UDP port 9 sihirli paketiyle gönderilir. Cihaz kontrol komutları mevcut `/ws/agent` kanalı üzerinden iletilip canlı `UiEvent` ile panele yansıtılır.

**Tech Stack:** Rust (Axum 0.8, Tokio, SQLx/SQLite, tokio-tungstenite, rust-embed), Vanilla JS/HTML/CSS, gömülü noVNC (ES module RFB client), Linux `x11vnc`/`loginctl`/`systemctl`/`shutdown`, Windows `shutdown`/`LockWorkStation`/yerel VNC.

**Spec:** `docs/superpowers/specs/2027-01-01-vnc-wol-device-control-design.md`

## Global Constraints

- Tüm arayüz metinleri, hata mesajları ve durum etiketleri Türkçe olmalıdır.
- Web paneli internetsiz yerel okul ağında çalışmalıdır; noVNC dosyaları harici CDN kullanmadan `crates/server/web/vendor/novnc/` altına gömülmelidir (`rust-embed`).
- Protokol değişiklikleri eski ajanlarla geriye dönük uyumlu olmalıdır (`#[serde(default)]` ile yeni opsiyonel alanlar).
- VNC oturumları tek kullanımlık olmalı, yalnızca doğrulanmış yönetici oturumu (`/ws/vnc-ui`) ve geçerli `AGENT_TOKEN` (`/ws/vnc-agent`) ile eşleşmelidir.
- Tahtalarda VNC dış ağa dinlememelidir (Linux'ta `x11vnc -localhost -nopw -once`, Windows'ta varsayılan `127.0.0.1:5900`).
- Tüm `cargo test --workspace` testleri her görev sonunda geçmelidir.

## Review Focus

- **Eski ajan uyumluluğu:** `mac_address`/`broadcast_ip`/`subnet_cidr` alanlarını göndermeyen eski bir ajan `Register` mesajı yolladığında sunucu bunu hatasız kabul etmeli ve yöneticinin elle girdiği MAC bilgisini silmemelidir (Task 1 & Task 2 testleri).
- **Geçersiz veya farklı biçimli MAC adresleri:** `aa-bb-cc-dd-ee-ff`, `AABBCCDDEEFF`, küçük harf veya geçersiz uzunluktaki MAC girdileri sunucu tarafında doğru normalize edilmeli veya 400 Bad Request ile reddedilmelidir (Task 1 & Task 2 testleri).
- **VNC oturum yarışması ve zaman aşımı:** Tarayıcı bağlanmadan ajan düşerse veya ajan 30 sn içinde `/ws/vnc-agent/{session_id}` bağlantısı açmazsa oturum sızıntı bırakmadan temizlenmeli ve tekrar aynı `session_id` kullanılamamalıdır (Task 5 testi).
- **Hedef VLAN'da açık röle ajan olmaması:** Kapalı bir tahtaya WoL atıldığında aynı `subnet_cidr` içinde başka çevrimiçi ajan yoksa istek çökmemeli; sunucu yerel broadcast'i deneyip yanıtta `relay_board_id: None` ve açıklayıcı Türkçe bilgi dönmelidir (Task 3 testi).
- **Kapatma/Yeniden Başlatma gecikmesi ve çevrimdışı hedefler:** Toplu cihaz kontrolünde bazı tahtalar çevrimdışıysa, çevrimiçi olanlara komut iletilirken çevrimdışı olanlar anında `"Tahta çevrimdışı"` olarak raporlanmalı ve `delay_secs` üst sınırı (en fazla 3600 sn) doğrulanmalıdır (Task 4 testi).

---

### Task 1: Protokol Tipleri, MAC Doğrulama ve WoL Sihirli Paket Yardımcıları

**Files:**
- Modify: `crates/protocol/src/lib.rs`
- Test: `crates/protocol/src/lib.rs` (unit tests)

**Interfaces:**
- Consumes: `crates/protocol/src/lib.rs` içindeki mevcut `AgentToServer`, `ServerToAgent`, `BoardSummary`, `UiEvent`, `ProtocolError`.
- Produces:
  - `DeviceControlAction` (`Shutdown`, `Reboot`, `CancelShutdown`, `LockScreen`, `Logout`) + `label_tr(&self) -> &'static str`
  - `DeviceControlStatus { command_id, board_id, board_name, action, ok, error, updated_at }`
  - `WolDispatchResult { request_id, board_id, board_name, mac_address, sent_from_server, relay_board_id, relay_board_name, relay_ok, error, updated_at }`
  - `AgentToServer::Register` (ek `#[serde(default)] mac_address/broadcast_ip/subnet_cidr`), `AgentToServer::DeviceControlResult`, `AgentToServer::WolRelayResult`, `AgentToServer::VncError`
  - `ServerToAgent::DeviceControl`, `ServerToAgent::SendWol`, `ServerToAgent::StartVnc`, `ServerToAgent::StopVnc`
  - `BoardSummary` (ek `#[serde(default)] mac_address/broadcast_ip/subnet_cidr`)
  - `UiEvent::DeviceControlUpdated(DeviceControlStatus)`, `UiEvent::WolResultUpdated(WolDispatchResult)`
  - `normalize_mac_address(raw: &str) -> Result<String, ProtocolError>`
  - `build_wol_magic_packet(mac: &str) -> Result<[u8; 102], ProtocolError>`

- [ ] **Step 1: Write the failing test**

`crates/protocol/src/lib.rs` içindeki `#[cfg(test)] mod tests` bloğuna şu testleri ekle:

```rust
#[test]
fn test_normalize_mac_address_and_magic_packet() {
    assert_eq!(normalize_mac_address("aa-bb-cc-dd-ee-ff").unwrap(), "AA:BB:CC:DD:EE:FF");
    assert_eq!(normalize_mac_address("00:11:22:33:44:55").unwrap(), "00:11:22:33:44:55");
    assert_eq!(normalize_mac_address("aabbccddeeff").unwrap(), "AA:BB:CC:DD:EE:FF");
    assert!(normalize_mac_address("GG:11:22:33:44:55").is_err());
    assert!(normalize_mac_address("AA:BB:CC").is_err());

    let pkt = build_wol_magic_packet("01:23:45:67:89:AB").unwrap();
    assert_eq!(pkt.len(), 102);
    assert_eq!(&pkt[0..6], &[0xFF; 6]);
    for i in 0..16 {
        assert_eq!(&pkt[6 + i * 6..12 + i * 6], &[0x01, 0x23, 0x45, 0x67, 0x89, 0xAB]);
    }
}

#[test]
fn test_legacy_register_deserializes_without_network_fields() {
    let legacy_json = r#"{"type":"Register","board_id":"b1","board_name":"10-A","hostname":"h1","active_user":null,"is_locked":false,"agent_version":"0.5.4"}"#;
    let decoded: AgentToServer = serde_json::from_str(legacy_json).unwrap();
    match decoded {
        AgentToServer::Register { mac_address, broadcast_ip, subnet_cidr, .. } => {
            assert_eq!(mac_address, None);
            assert_eq!(broadcast_ip, None);
            assert_eq!(subnet_cidr, None);
        }
        other => panic!("Beklenmeyen varyant: {other:?}"),
    }
}

#[test]
fn test_device_control_wol_vnc_messages_roundtrip() {
    let msgs = vec![
        ServerToAgent::DeviceControl {
            command_id: "cmd-1".into(),
            action: DeviceControlAction::Shutdown,
            delay_secs: 30,
            message: Some("Tahta kapanıyor".into()),
        },
        ServerToAgent::SendWol {
            request_id: "req-1".into(),
            target_board_id: "b2".into(),
            mac_address: "AA:BB:CC:DD:EE:FF".into(),
            broadcast_ip: Some("10.10.20.255".into()),
        },
        ServerToAgent::StartVnc { session_id: "vnc-1".into(), view_only: false },
        ServerToAgent::StopVnc { session_id: "vnc-1".into() },
    ];
    for msg in msgs {
        let json = serde_json::to_string(&msg).unwrap();
        let back: ServerToAgent = serde_json::from_str(&json).unwrap();
        assert_eq!(msg, back);
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p protocol`
Expected: FAIL (`normalize_mac_address`, `build_wol_magic_packet`, `DeviceControlAction` vb. tanımsız).

- [ ] **Step 3: Implement protocol types and helpers in `crates/protocol/src/lib.rs`**

- `ProtocolError::InvalidMacAddress(String)` varyantını ekle.
- `DeviceControlAction` (`#[serde(rename_all = "snake_case")]`) enum'unu ve `label_tr(&self) -> &'static str` metodunu tanımla.
- `DeviceControlStatus` ve `WolDispatchResult` struct'larını tanımla.
- `AgentToServer::Register` ve `BoardSummary` içine `#[serde(default)] pub mac_address: Option<String>`, `broadcast_ip: Option<String>`, `subnet_cidr: Option<String>` alanlarını ekle.
- `AgentToServer`, `ServerToAgent`, `UiEvent` yeni varyantlarını ekle; mevcut tüm test literal'lerini yeni opsiyonel alanlarla (`None`) güncelle.
- `normalize_mac_address` (ayırıcıları `:`/`-`/`.` temizle, 12 hex karakter doğrula, büyük harf `XX:XX:XX:XX:XX:XX` döndür) ve `build_wol_magic_packet` (102 bayt) fonksiyonlarını yaz.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p protocol`
Expected: PASS (tüm protocol testleri yeşil).

- [ ] **Step 5: Commit**

```bash
git add crates/protocol/src/lib.rs
git commit -m "feat(protocol): add VNC, Wake-on-LAN and device control message types"
```

---

### Task 2: Veritabanı Migration ve Tahta Ağ Bilgisi API'si

**Files:**
- Create: `crates/server/migrations/0006_device_control_and_wol.sql`
- Modify: `crates/server/src/db.rs`
- Modify: `crates/server/src/ws.rs`
- Modify: `crates/server/src/api.rs`
- Modify: `crates/server/src/lib.rs`
- Test: `crates/server/tests/api_and_ws.rs`

**Interfaces:**
- Consumes: `protocol::normalize_mac_address`, `protocol::BoardSummary`, `protocol::AgentToServer::Register`.
- Produces:
  - `Db::upsert_board_on_register(..., mac_address: Option<&str>, broadcast_ip: Option<&str>, subnet_cidr: Option<&str>) -> Result<BoardSummary, DbError>`
  - `Db::update_board_network(&self, id: &str, mac_address: Option<&str>, broadcast_ip: Option<&str>, subnet_cidr: Option<&str>) -> Result<Option<BoardSummary>, DbError>`
  - `PATCH /api/boards/{id}/network` (`UpdateBoardNetworkRequest { mac_address, broadcast_ip, subnet_cidr }`)

- [ ] **Step 1: Write the failing test**

`crates/server/tests/api_and_ws.rs` içine `test_board_network_register_preserves_manual_mac_and_patch_validates` testini ekle:
- `PATCH /api/boards/{id}/network` ile `aa-bb-cc-dd-ee-ff` ve `192.168.10.255` güncelle → `200 OK` ve `mac_address == Some("AA:BB:CC:DD:EE:FF")`.
- Geçersiz MAC (`"ZZ:11"`) gönder → `400 Bad Request`.
- Ajan `mac_address: None` ile tekrar `Register` olduğunda elle girilen `AA:BB:CC:DD:EE:FF` değerinin korunduğunu doğrula.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p server --test api_and_ws test_board_network`
Expected: FAIL (`/api/boards/{id}/network` yok ve `BoardSummary` veritabanında bu sütunlar yok).

- [ ] **Step 3: Implement migration, DB methods and API route**

- `crates/server/migrations/0006_device_control_and_wol.sql`:
  ```sql
  ALTER TABLE boards ADD COLUMN mac_address TEXT;
  ALTER TABLE boards ADD COLUMN broadcast_ip TEXT;
  ALTER TABLE boards ADD COLUMN subnet_cidr TEXT;
  CREATE INDEX IF NOT EXISTS idx_boards_subnet_cidr ON boards (subnet_cidr);
  ```
- `crates/server/src/db.rs`:
  - `BoardRow` ve `list_boards` / `get_board` sorgularına `b.mac_address, b.broadcast_ip, b.subnet_cidr` ekle.
  - `upsert_board_on_register` içinde `ON CONFLICT(id) DO UPDATE SET` kısmında `mac_address = COALESCE(excluded.mac_address, boards.mac_address)` (aynı şekilde `broadcast_ip` ve `subnet_cidr`) kullan.
  - `update_board_network` metodunu ekle.
- `crates/server/src/ws.rs`: `AgentToServer::Register` içindeki `mac_address` (varsa `normalize_mac_address` ile normalize ederek), `broadcast_ip` ve `subnet_cidr` değerlerini `upsert_board_on_register` çağrısına geçir.
- `crates/server/src/api.rs` & `lib.rs`: `PATCH /api/boards/{id}/network` işleyicisini (`api::update_board_network`) ekle; MAC varsa `normalize_mac_address` ile doğrula, `broadcast_ip` varsa `std::net::Ipv4Addr::from_str` ile doğrula, güncellenen tahtayı `UiEvent::BoardUpdated` ile yayınla.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p server`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server/migrations/0006_device_control_and_wol.sql crates/server/src/db.rs crates/server/src/ws.rs crates/server/src/api.rs crates/server/src/lib.rs crates/server/tests/api_and_ws.rs
git commit -m "feat(server): store board MAC/subnet/broadcast and add network update API"
```

---

### Task 3: Sunucu Wake-on-LAN Motoru ve Çoklu VLAN Rölesi

**Files:**
- Create: `crates/server/src/wol.rs`
- Modify: `crates/server/src/lib.rs`
- Modify: `crates/server/src/ws.rs`
- Test: `crates/server/tests/api_and_ws.rs`

**Interfaces:**
- Consumes: `protocol::build_wol_magic_packet`, `protocol::ServerToAgent::SendWol`, `protocol::AgentToServer::WolRelayResult`, `protocol::UiEvent::WolResultUpdated`, `AppState::online_board_ids`, `AppState::send_to_agent`.
- Produces:
  - `wol::send_wol_boards` → `POST /api/boards/wol` (`WolRequest { board_ids: Vec<String> }`, yanıt `{ results: Vec<WolDispatchResult> }`)
  - `wol::pick_vlan_relay_board(target: &BoardSummary, all_boards: &[BoardSummary], online_ids: &HashSet<String>) -> Option<&BoardSummary>`
  - `wol::send_magic_packet_udp(mac: &str, broadcast_ip: Option<&str>) -> Result<(), String>`

- [ ] **Step 1: Write the failing test**

`crates/server/tests/api_and_ws.rs` içine şu testleri ekle:
1. `test_wol_uses_online_relay_in_same_vlan`:
   - `board-relay` (`subnet_cidr: Some("10.20.30.0/24")`, çevrimiçi) ve `board-target` (`mac_address: Some("AA:BB:CC:DD:EE:FF")`, `subnet_cidr: Some("10.20.30.0/24")`, çevrimdışı) kaydet.
   - `POST /api/boards/wol` ile `board-target` için WoL gönder.
   - Yanıtta `relay_board_id == Some("board-relay")` olduğunu ve `board-relay` WebSocket'ine `ServerToAgent::SendWol` geldiğini doğrula.
   - `board-relay` `AgentToServer::WolRelayResult { ok: true, .. }` gönderdiğinde UI WebSocket'ine `UiEvent::WolResultUpdated` düştüğünü doğrula.
2. `test_wol_without_relay_in_vlan_still_succeeds_with_note`:
   - Aynı VLAN'da başka açık ajan yokken `POST /api/boards/wol` çağrısı `200 OK`, `relay_board_id == None` dönmeli.
   - MAC adresi olmayan tahta için sonuçta `error` alanında `"MAC adresi tanımlı değil"` bulunmalı.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p server --test api_and_ws test_wol`
Expected: FAIL (`POST /api/boards/wol` mevcut değil).

- [ ] **Step 3: Implement `crates/server/src/wol.rs` and wire into router & ws**

- `pick_vlan_relay_board`: `target.id` hariç çevrimiçi tahtalar arasından önce aynı `subnet_cidr`, yoksa aynı `broadcast_ip` değerine sahip ilk tahtayı seç.
- `send_magic_packet_udp`: `tokio::net::UdpSocket::bind("0.0.0.0:0")`, `set_broadcast(true)`, `build_wol_magic_packet(mac)` sonucunu `255.255.255.255:9` ve varsa `{broadcast_ip}:9` adresine gönder.
- `send_wol_boards`: Her hedef tahta için MAC kontrolü yap, sunucu UDP gönderimini dene, röle varsa `ServerToAgent::SendWol` ilet, sonucu `WolDispatchResult` listesi olarak döndür ve `UiEvent::WolResultUpdated` yayınla.
- `crates/server/src/ws.rs`: `AgentToServer::WolRelayResult` geldiğinde ilgili `UiEvent::WolResultUpdated` olayını yayınla.
- `crates/server/src/lib.rs`: `pub mod wol;` ve `.route("/api/boards/wol", post(wol::send_wol_boards))`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p server`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/wol.rs crates/server/src/ws.rs crates/server/src/lib.rs crates/server/tests/api_and_ws.rs
git commit -m "feat(server): add Wake-on-LAN engine with cross-VLAN online agent relay"
```

---

### Task 4: Sunucu Cihaz Kontrolü API'si (Kapat / Yeniden Başlat / Kilitle / Oturumu Kapat)

**Files:**
- Create: `crates/server/src/device_control.rs`
- Modify: `crates/server/src/ws.rs`
- Modify: `crates/server/src/lib.rs`
- Test: `crates/server/tests/api_and_ws.rs`

**Interfaces:**
- Consumes: `protocol::DeviceControlAction`, `protocol::ServerToAgent::DeviceControl`, `protocol::AgentToServer::DeviceControlResult`, `protocol::UiEvent::DeviceControlUpdated`.
- Produces:
  - `device_control::dispatch_device_control` → `POST /api/boards/control`
  - Request: `{ board_ids: Vec<String>, action: DeviceControlAction, delay_secs: Option<u32>, message: Option<String> }`
  - Response: `{ command_id: String, sent_boards: Vec<String>, offline_boards: Vec<String> }`

- [ ] **Step 1: Write the failing test**

`crates/server/tests/api_and_ws.rs` içine `test_device_control_dispatch_and_result_broadcast` testini ekle:
- `board-online` çevrimiçi, `board-offline` çevrimdışı olsun.
- `POST /api/boards/control` (`action: "shutdown"`, `delay_secs: 30`, `message: "Ders bitti"`) gönder.
- Yanıtta `sent_boards == ["board-online"]`, `offline_boards == ["board-offline"]` doğrula.
- `board-online` WebSocket'ine `ServerToAgent::DeviceControl { action: Shutdown, delay_secs: 30, .. }` geldiğini doğrula.
- `board-online` `AgentToServer::DeviceControlResult { ok: true, .. }` döndüğünde UI WS'ine `UiEvent::DeviceControlUpdated` geldiğini doğrula.
- `delay_secs: 5000` gönderildiğinde `400 Bad Request` döndüğünü doğrula.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p server --test api_and_ws test_device_control`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/server/src/device_control.rs` and wire into router & ws**

- `MAX_DELAY_SECS = 3600`, `MAX_MESSAGE_CHARS = 240`.
- Boş `board_ids` veya sınır aşan `delay_secs`/`message` için `400 Bad Request`.
- Çevrimiçi tahtalara `ServerToAgent::DeviceControl` gönder; çevrimdışı olanları `offline_boards` dizisine ekle.
- `crates/server/src/ws.rs`: `AgentToServer::DeviceControlResult` geldiğinde tahta adını çekip `UiEvent::DeviceControlUpdated` yayınla.
- `crates/server/src/lib.rs`: `pub mod device_control;` ve `.route("/api/boards/control", post(device_control::dispatch_device_control))`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p server`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/device_control.rs crates/server/src/ws.rs crates/server/src/lib.rs crates/server/tests/api_and_ws.rs
git commit -m "feat(server): add device power and session control API with live status events"
```

---

### Task 5: Sunucu VNC Ters Tünel Köprüsü

**Files:**
- Create: `crates/server/src/vnc.rs`
- Modify: `crates/server/src/state.rs`
- Modify: `crates/server/src/ws.rs`
- Modify: `crates/server/src/lib.rs`
- Test: `crates/server/tests/api_and_ws.rs`

**Interfaces:**
- Consumes: `AuthenticatedAdmin`, `extract_bearer_token`, `extract_session_token`, `ServerToAgent::StartVnc`, `ServerToAgent::StopVnc`, `AgentToServer::VncError`.
- Produces:
  - `AppState` VNC oturum kayıt defteri (`create_vnc_session`, `take_vnc_ui_slot`, `take_vnc_agent_slot`, `fail_vnc_session`, `remove_vnc_session`)
  - `POST /api/boards/{id}/vnc/session` → `{ session_id, board_id, board_name, view_only, url }`
  - `GET /ws/vnc-ui/{session_id}` (cookie oturumu zorunlu)
  - `GET /ws/vnc-agent/{session_id}` (Bearer `AGENT_TOKEN` zorunlu)

- [ ] **Step 1: Write the failing test**

`crates/server/tests/api_and_ws.rs` içine `test_vnc_session_binary_bridge_and_single_use` testini ekle:
- Çevrimdışı tahta için `POST /api/boards/{id}/vnc/session` → `400 Bad Request`.
- Çevrimiçi tahta için `POST /api/boards/{id}/vnc/session` → `200 OK` ve `session_id` dönmeli; ajana `ServerToAgent::StartVnc { session_id, .. }` gelmeli.
- UI istemcisi cookie ile `/ws/vnc-ui/{session_id}` ve sahte ajan Bearer token ile `/ws/vnc-agent/{session_id}` bağlantısı açsın.
- Ajan `b"RFB 003.008\n"` ikili mesajı yolladığında UI'ın aynısını aldığını, UI `b"CLIENT_INPUT"` yolladığında ajanın aynısını aldığını doğrula.
- Aynı `session_id` ile ikinci bir `/ws/vnc-ui/{session_id}` isteğinin `404`/`410` reddedildiğini ve UI kapandığında ajana `ServerToAgent::StopVnc` gittiğini doğrula.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p server --test api_and_ws test_vnc_session`
Expected: FAIL.

- [ ] **Step 3: Implement `crates/server/src/vnc.rs` and `AppState` VNC session rendezvous**

- Her oturum için `tokio::sync::oneshot` çifti (veya iki yönlü `WebSocket` rendezvous kanalı): UI ve Ajan hangi sırayla bağlanırsa bağlansın (30 sn TTL içinde) iki soket birleşip `tokio::select!` ile çift yönlü `Message::Binary` aktarsın.
- Herhangi bir taraf bağlantıyı kapattığında diğer sokete `Message::Close` gönder, oturumu `HashMap`'ten sil ve ajana `ServerToAgent::StopVnc { session_id }` yolla.
- Ajan `AgentToServer::VncError { session_id, error }` gönderirse bekleyen UI soketine metin/close hata mesajı iletip oturumu sonlandır.
- Arka planda 30 sn TTL sonunda eşleşmemiş oturumları otomatik temizle.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p server`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server/src/vnc.rs crates/server/src/state.rs crates/server/src/ws.rs crates/server/src/lib.rs crates/server/tests/api_and_ws.rs
git commit -m "feat(server): add VNC reverse WebSocket tunnel bridge"
```

---

### Task 6: Ajan Ağ Keşfi, WoL Rölesi, Cihaz Kontrolü ve VNC Ters Tüneli

**Files:**
- Create: `crates/agent/src/network.rs`
- Create: `crates/agent/src/device_control.rs`
- Create: `crates/agent/src/vnc_tunnel.rs`
- Modify: `crates/agent/src/lib.rs`
- Modify: `crates/agent/src/config.rs`
- Modify: `crates/agent/src/ws_client.rs`
- Test: `crates/agent/tests/agent_tests.rs`

**Interfaces:**
- Consumes: `protocol::*`, `crate::session::{detect_session, SessionInfo}`, `crate::config::AgentConfig`.
- Produces:
  - `network::NetworkInfo { mac_address, broadcast_ip, subnet_cidr }` + `detect_primary_network() -> NetworkInfo` + `send_local_wol(mac: &str, broadcast_ip: Option<&str>) -> Result<(), String>`
  - `device_control::execute_device_control(action: DeviceControlAction, delay_secs: u32, message: Option<&str>, session: &SessionInfo) -> Result<(), String>`
  - `vnc_tunnel::VncTunnelManager` (`start_session`, `stop_session`, `stop_all`) + `ws_url_to_vnc_agent_url(server_ws_url: &str, session_id: &str) -> Result<String, String>`
  - `AgentConfig::vnc_addr: String` (`--vnc-addr` / `VNC_ADDR`, varsayılan `"127.0.0.1:5900"`).

- [ ] **Step 1: Write the failing test**

`crates/agent/tests/agent_tests.rs` (ve modül içi unit testler) içine şu testleri ekle:
- `test_ws_url_to_vnc_agent_url`: `ws://192.168.1.10:8080/ws/agent` + `sess-1` → `ws://192.168.1.10:8080/ws/vnc-agent/sess-1`; `wss://mys.okul/ws/agent` → `wss://mys.okul/ws/vnc-agent/sess-1`.
- `test_parse_linux_default_iface_and_ipv4_cidr`: örnek `/proc/net/route` ve `ip -4 -o addr show` çıktılarından varsayılan arayüz, `subnet_cidr` ve `broadcast_ip` hesaplamasını doğrula.
- `test_vnc_tcp_to_ws_bridge`: yerel mock TCP echo sunucusu ile mock WebSocket sunucusu arasında `bridge_tcp_and_ws` fonksiyonunun çift yönlü ikili veri taşıdığını doğrula.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p agent`
Expected: FAIL (yeni modüller ve fonksiyonlar yok).

- [ ] **Step 3: Implement `network.rs`, `device_control.rs`, `vnc_tunnel.rs` and wire into `ws_client.rs`**

- `network.rs`:
  - Linux: `/proc/net/route` (Destination `00000000`) ile varsayılan arayüz adını bul, `/sys/class/net/<iface>/address` içinden MAC oku ve `ip -4 -o addr show dev <iface>` çıktısından `subnet_cidr` ile `broadcast_ip` hesapla.
  - Windows: `powershell`/`ipconfig` veya `getmac` çıktısından aktif arayüz MAC ve IPv4/mask bilgisini ayrıştırıp `broadcast_ip`/`subnet_cidr` hesapla (hata durumunda `NetworkInfo::default()`, asla panikleme).
  - `send_local_wol`: `tokio::net::UdpSocket::bind("0.0.0.0:0")`, `set_broadcast(true)`, `255.255.255.255:9` ve varsa `broadcast_ip:9` hedeflerine 102 bayt sihirli paket gönder.
- `device_control.rs`:
  - Linux: `Shutdown` (`delay_secs == 0` → `systemctl poweroff`, `>0` → `shutdown -h +{mins}` veya `sleep` + `systemctl poweroff`), `Reboot`, `CancelShutdown` (`shutdown -c`), `LockScreen` (`loginctl lock-sessions`), `Logout` (`loginctl terminate-user <active_user>`).
  - Windows: `Shutdown` (`shutdown /s /t <delay_secs> /f` + varsa `/c <msg>`), `Reboot` (`shutdown /r /t <delay_secs> /f`), `CancelShutdown` (`shutdown /a`), `LockScreen` (`rundll32.exe user32.dll,LockWorkStation`), `Logout` (`shutdown /l`).
- `vnc_tunnel.rs`:
  - Linux: Boş yerel port bul (`TcpListener::bind("127.0.0.1:0")`), portu bırakıp `x11vnc -localhost -nopw -once -noxdamage -shared -rfbport <port> -display <display>` (varsa `-auth <xauth>`, `-viewonly` eğer `view_only`) başlat; port hazır olana kadar 200ms aralıkla en fazla 5 sn bekle; `x11vnc` yoksa `AgentToServer::VncError` gönder.
  - Windows: `config.vnc_addr` (varsayılan `127.0.0.1:5900`) adresine TCP bağlan; bağlanamazsa `"Windows VNC sunucusuna (127.0.0.1:5900) bağlanılamadı. TightVNC/UltraVNC kurulu ve çalışıyor mu?"` hatasını `VncError` ile gönder.
  - Ters WebSocket (`/ws/vnc-agent/{session_id}`, `Authorization: Bearer <token>`) aç ve `tokio::io::split(tcp)` ↔ `ws.split()` arasında çift yönlü köprü kur. `StopVnc` veya bağlantı kopuşunda `Child::kill()` ile `x11vnc` temizle.
- `ws_client.rs`:
  - `Register` mesajına `detect_primary_network()` bilgilerini ekle.
  - `ServerToAgent::DeviceControl`, `SendWol`, `StartVnc`, `StopVnc` kollarını ekle.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p agent`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/agent/src/network.rs crates/agent/src/device_control.rs crates/agent/src/vnc_tunnel.rs crates/agent/src/lib.rs crates/agent/src/config.rs crates/agent/src/ws_client.rs crates/agent/tests/agent_tests.rs
git commit -m "feat(agent): add MAC/subnet discovery, WoL relay, device control and VNC reverse tunnel"
```

---

### Task 7: Gömülü noVNC Yeni Sekme İstemcisi ve Web Paneli Entegrasyonu

**Files:**
- Create: `crates/server/web/vendor/novnc/` (noVNC çekirdek ES modülleri — `core/rfb.js` ve bağımlılıkları)
- Create: `crates/server/web/vnc.html`
- Create: `crates/server/web/vnc.js`
- Create: `crates/server/web/vnc.css`
- Modify: `crates/server/web/index.html`
- Modify: `crates/server/web/app.js`
- Modify: `crates/server/web/styles.css`
- Test: `crates/server/tests/static_ui.rs`

**Interfaces:**
- Consumes: `POST /api/boards/{id}/vnc/session`, `GET /ws/vnc-ui/{session_id}`, `POST /api/boards/wol`, `POST /api/boards/control`, `PATCH /api/boards/{id}/network`, `UiEvent::DeviceControlUpdated`, `UiEvent::WolResultUpdated`.
- Produces:
  - `/vnc.html?session=<id>&board=<name>&view_only=<0|1>` yeni sekme VNC arayüzü.
  - Sol cihaz listesinde tekil hızlı aksiyonlar + seçili tahtalara toplu güç/WoL çubuğu + onay/gecikme modalı + MAC/Broadcast düzenleme alanları.
  - Ekran Önizleme kartlarında ve lightbox penceresinde "Yeni Sekmede VNC" düğmesi.

- [ ] **Step 1: Write the failing test**

`crates/server/tests/static_ui.rs` içine `test_vnc_static_assets_are_embedded_and_served` testini ekle:
- `GET /vnc.html` → `200 OK`, `text/html`, içeriğinde `vnc.js` ve `ETAP MYS` var.
- `GET /vnc.js` → `200 OK`, `text/javascript`, içeriğinde `/ws/vnc-ui/` ve `RFB` var.
- `GET /vendor/novnc/core/rfb.js` → `200 OK`, `text/javascript`.
- `GET /index.html` → `device-control-modal` ve `bulk-wol-btn` öğelerini içeriyor.

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -p server --test static_ui`
Expected: FAIL (`vnc.html`, `vnc.js`, `vendor/novnc/core/rfb.js` mevcut değil).

- [ ] **Step 3: Embed noVNC and implement VNC page + Web Panel controls**

- Resmi noVNC (`core/` klasörü, MPL-2.0 lisans dosyasıyla birlikte) dosyalarını `crates/server/web/vendor/novnc/` altına yerleştir (harici CDN yok).
- `vnc.html`, `vnc.js`, `vnc.css`:
  - URL query'den `session`, `board`, `view_only` parametrelerini oku.
  - `RFB` örneğini `ws(s)://<host>/ws/vnc-ui/<session>` ile başlat (`scaleViewport = true`, `resizeSession = false`).
  - Üst araç çubuğu: Tahta adı, bağlantı durum rozeti, **Salt İzleme / Kontrol** düğmesi (`rfb.viewOnly`), **Ekrana Sığdır / 1:1** (`rfb.scaleViewport`), **Tam Ekran**, **Ctrl+Alt+Del** (`rfb.sendCtrlAltDel()`), **Bağlantıyı Kes**.
- `index.html`, `app.js`, `styles.css`:
  - Cihaz listesi satırlarına hızlı düğmeler ekle:
    - Çevrimiçiyse: **🖥️ VNC** (tıklayınca `POST /api/boards/{id}/vnc/session` çağırıp yeni sekmede `window.open(url, "_blank", "noopener")` açar; popup engelleyicisine takılmamak için önce boş sekme açıp sonra `win.location = url` atar).
    - Çevrimdışıysa ve MAC varsa: **⚡ Uyandır** (`POST /api/boards/wol`).
    - Her zaman: **⏻** (veya menü) ile Kapat / Yeniden Başlat / Kilitle / Oturumu Kapat.
  - Sol panelde tahta seçiliyse toplu kontrol çubuğu: **⚡ Uyandır**, **⏻ Kapat**, **🔄 Yeniden Başlat**, **🔒 Kilitle**.
  - Onay & gecikme modalı (`#device-control-modal`): Hedef tahta sayısı/adları, **Anında (0 sn)** / **15 sn** / **30 sn** / **60 sn** seçeneği, opsiyonel uyarı metni ve "Onayla ve Gönder" düğmesi.
  - Tahta düzenleme modalına (`#rename-modal`) `MAC Adresi` (`AA:BB:CC:DD:EE:FF`) ve `Broadcast IP` (`192.168.x.255`) alanlarını ekle (`PATCH /api/boards/{id}/network`).
  - Ekran Önizleme kartlarına ve lightbox penceresine **🖥️ VNC ile Bağlan** düğmesi ekle.
  - `handleUiEvent` içinde `DeviceControlUpdated` ve `WolResultUpdated` olayları için canlı toast bildirimi göster.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -p server --test static_ui`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/server/web/ crates/server/tests/static_ui.rs
git commit -m "feat(web-ui): add embedded noVNC tab, Wake-on-LAN and device control UI"
```

---

### Task 8: Debian Paket Bağımlılıkları ve Tam Workspace Doğrulaması

**Files:**
- Modify: `scripts/build-deb.sh`
- Modify: `deploy/deb/agent/agent.env`

**Interfaces:**
- Consumes: Task 1–7 çıktıları.
- Produces: `x11vnc` ve `ethtool` destekli `.deb` paketi tanımı + temiz derlenen ve testleri geçen tüm workspace.

- [ ] **Step 1: Update packaging files**

- `scripts/build-deb.sh` içinde `Recommends:` (veya `Depends:`) satırına `x11vnc, ethtool` ekle (`Recommends: x11vnc, ethtool, zenity | kdialog, chromium | firefox-esr, dconf-cli` veya doğrudan `Depends:` içine `x11vnc` eklenmesi — Pardus ETAP deposunda `x11vnc` standart pakettir).
- `deploy/deb/agent/agent.env` içine `# VNC_ADDR=127.0.0.1:5900` açıklama satırı ekle.

- [ ] **Step 2: Run full workspace tests and lint checks**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets`
Expected: Tüm testler PASS, clippy hatası 0.

- [ ] **Step 3: Commit**

```bash
git add scripts/build-deb.sh deploy/deb/agent/agent.env
git commit -m "chore(packaging): add x11vnc and ethtool to agent deb package"
```
