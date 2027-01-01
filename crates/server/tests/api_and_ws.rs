use futures_util::{SinkExt, StreamExt};
use protocol::{
    AgentToServer, AnnouncementSummary, BoardSummary, DeliveryRecord, DeliveryStatus, ReplyType,
    ServerToAgent, UiEvent,
};
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_TYPE, COOKIE, SET_COOKIE};
use reqwest::StatusCode;
use serde_json::{json, Value};
use server::config::Config;
use server::db::Db;
use server::state::AppState;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

struct TestServer {
    addr: SocketAddr,
    agent_token: String,
    admin_user: String,
    admin_password: String,
}

impl TestServer {
    async fn start() -> Self {
        let db = Db::connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite bağlanmalı");
        let config = Config {
            bind_addr: "127.0.0.1:0".to_string(),
            database_url: "sqlite::memory:".to_string(),
            agent_token: "test-agent-secret-token".to_string(),
            admin_user: "admin".to_string(),
            admin_password: "super-secret-password".to_string(),
            cookie_secure: false,
            updates_dir: std::path::PathBuf::from("updates"),
        };
        let agent_token = config.agent_token.clone();
        let admin_user = config.admin_user.clone();
        let admin_password = config.admin_password.clone();

        let state = Arc::new(AppState::new(db, config));
        let app = server::build_router(state);

        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test listener bind edilmeli");
        let addr = listener.local_addr().expect("local_addr alınmalı");

        tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .expect("test sunucusu çalışmalı");
        });

        Self {
            addr,
            agent_token,
            admin_user,
            admin_password,
        }
    }

    fn http_url(&self, path: &str) -> String {
        format!("http://{}{}", self.addr, path)
    }

    fn ws_url(&self, path: &str) -> String {
        format!("ws://{}{}", self.addr, path)
    }

    async fn login_and_get_cookie(&self, client: &reqwest::Client) -> String {
        let resp = client
            .post(self.http_url("/api/login"))
            .json(&json!({
                "username": self.admin_user,
                "password": self.admin_password,
            }))
            .send()
            .await
            .expect("login isteği gönderilmeli");
        assert_eq!(resp.status(), StatusCode::OK);

        let set_cookie = resp
            .headers()
            .get(SET_COOKIE)
            .expect("Set-Cookie başlığı olmalı")
            .to_str()
            .expect("Set-Cookie geçerli ASCII olmalı")
            .to_string();
        assert!(
            set_cookie.contains("etap_mys_session="),
            "Çerez adı etap_mys_session olmalı: {set_cookie}"
        );
        assert!(
            set_cookie.contains("HttpOnly"),
            "Çerez HttpOnly olmalı: {set_cookie}"
        );
        assert!(
            set_cookie.contains("SameSite=Lax"),
            "Çerez SameSite=Lax olmalı: {set_cookie}"
        );

        set_cookie
            .split(';')
            .next()
            .expect("cookie key=value")
            .to_string()
    }
}

async fn next_ui_event<S>(ws: &mut S) -> UiEvent
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let msg = timeout(Duration::from_secs(3), ws.next())
            .await
            .expect("UI WS mesajı zaman aşımına uğradı")
            .expect("UI WS akışı beklenmedik şekilde kapandı")
            .expect("UI WS mesaj hatası");
        if let Message::Text(text) = msg {
            return serde_json::from_str(&text).expect("UiEvent JSON ayrıştırılmalı");
        }
    }
}

async fn next_server_to_agent<S>(ws: &mut S) -> ServerToAgent
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    loop {
        let msg = timeout(Duration::from_secs(3), ws.next())
            .await
            .expect("Agent WS mesajı zaman aşımına uğradı")
            .expect("Agent WS akışı beklenmedik şekilde kapandı")
            .expect("Agent WS mesaj hatası");
        if let Message::Text(text) = msg {
            return serde_json::from_str(&text).expect("ServerToAgent JSON ayrıştırılmalı");
        }
    }
}

#[tokio::test]
async fn test_auth_login_cookie_and_protected_endpoints() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();

    // Giriş yapmadan korumalı uç noktalar 401 dönmeli
    let unauth_boards = client
        .get(srv.http_url("/api/boards"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_boards.status(), StatusCode::UNAUTHORIZED);

    let unauth_me = client.get(srv.http_url("/api/me")).send().await.unwrap();
    assert_eq!(unauth_me.status(), StatusCode::UNAUTHORIZED);

    // Yanlış şifre 401 dönmeli
    let bad_login = client
        .post(srv.http_url("/api/login"))
        .json(&json!({ "username": "admin", "password": "wrong" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);
    let err_json: Value = bad_login.json().await.unwrap();
    assert!(err_json.get("error").is_some());

    // Doğru giriş HttpOnly çerez vermeli
    let cookie = srv.login_and_get_cookie(&client).await;

    // Çerezle /api/me ve /api/boards 200 dönmeli
    let me_resp = client
        .get(srv.http_url("/api/me"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(me_resp.status(), StatusCode::OK);
    let me_body: Value = me_resp.json().await.unwrap();
    assert_eq!(me_body["username"], "admin");

    let boards_resp = client
        .get(srv.http_url("/api/boards"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(boards_resp.status(), StatusCode::OK);
    let boards: Vec<BoardSummary> = boards_resp.json().await.unwrap();
    assert!(boards.is_empty());

    // Hızlı cevap ayarları okuma/güncelleme
    let qr_put = client
        .put(srv.http_url("/api/settings/quick-replies"))
        .header(COOKIE, &cookie)
        .json(&json!({ "quick_replies": ["Anlaşıldı", "Yoldayım"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(qr_put.status(), StatusCode::OK);
    let updated_qr: Vec<String> = qr_put.json().await.unwrap();
    assert_eq!(updated_qr, vec!["Anlaşıldı", "Yoldayım"]);

    let qr_get = client
        .get(srv.http_url("/api/settings/quick-replies"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(qr_get.status(), StatusCode::OK);
    let fetched_qr: Vec<String> = qr_get.json().await.unwrap();
    assert_eq!(fetched_qr, vec!["Anlaşıldı", "Yoldayım"]);

    // Çıkış sonrası aynı çerez geçersiz olmalı
    let logout = client
        .post(srv.http_url("/api/logout"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::OK);

    let after_logout = client
        .get(srv.http_url("/api/boards"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(after_logout.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_agent_ws_auth_register_and_announcement_flow() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();

    // 1. Yanlış token ile /ws/agent 401 dönmeli
    let mut bad_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    bad_req
        .headers_mut()
        .insert("Authorization", HeaderValue::from_static("Bearer yanlis"));
    let bad_ws = tokio_tungstenite::connect_async(bad_req).await;
    match bad_ws {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status().as_u16(), 401);
        }
        other => panic!("Yanlış token için HTTP 401 bekleniyordu, gelen: {other:?}"),
    }

    // 2. Çerezsiz /ws/ui 401 dönmeli
    let ui_unauth_req = srv.ws_url("/ws/ui").into_client_request().unwrap();
    let ui_unauth = tokio_tungstenite::connect_async(ui_unauth_req).await;
    match ui_unauth {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status().as_u16(), 401);
        }
        other => panic!("Çerezsiz /ws/ui için HTTP 401 bekleniyordu, gelen: {other:?}"),
    }

    // 3. Yönetici giriş yapar ve /ws/ui'ye bağlanır
    let cookie = srv.login_and_get_cookie(&client).await;
    let mut ui_req = srv.ws_url("/ws/ui").into_client_request().unwrap();
    ui_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    let (mut ui_ws, _) = tokio_tungstenite::connect_async(ui_req)
        .await
        .expect("UI WS bağlanmalı");

    // 4. Doğru Bearer token ile ajan bağlanır ve Register gönderir
    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req)
        .await
        .expect("Agent WS bağlanmalı");

    let register = AgentToServer::Register {
        board_id: "board-10a".to_string(),
        board_name: "etap-10a".to_string(),
        hostname: "etap-10a.local".to_string(),
        active_user: Some("ogretmen1".to_string()),
        is_locked: false,
        agent_version: "0.1.0".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&register).unwrap().into()))
        .await
        .unwrap();

    // Ajan Registered almalı
    match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::Registered { server_time } => assert!(!server_time.is_empty()),
        other => panic!("Registered bekleniyordu, gelen: {other:?}"),
    }

    // Ardından ilk SignageSync yapılandırmasını almalı
    match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::SignageSync(cfg) => assert!(!cfg.server_time_utc.is_empty()),
        other => panic!("SignageSync bekleniyordu, gelen: {other:?}"),
    }

    // UI WS BoardUpdated (online=true) almalı
    match next_ui_event(&mut ui_ws).await {
        UiEvent::BoardUpdated(b) => {
            assert_eq!(b.id, "board-10a");
            assert!(b.online);
            assert_eq!(b.name, "etap-10a");
        }
        other => panic!("BoardUpdated bekleniyordu, gelen: {other:?}"),
    }

    // 5. Tahta adını güncelle (PATCH /api/boards/board-10a)
    let rename_resp = client
        .patch(srv.http_url("/api/boards/board-10a"))
        .header(COOKIE, &cookie)
        .json(&json!({ "name": "10-A Sınıfı" }))
        .send()
        .await
        .unwrap();
    assert_eq!(rename_resp.status(), StatusCode::OK);
    let renamed: BoardSummary = rename_resp.json().await.unwrap();
    assert_eq!(renamed.name, "10-A Sınıfı");

    match next_ui_event(&mut ui_ws).await {
        UiEvent::BoardUpdated(b) => assert_eq!(b.name, "10-A Sınıfı"),
        other => panic!("Rename sonrası BoardUpdated bekleniyordu, gelen: {other:?}"),
    }

    // 6. Yönetici duyuru gönderir
    let ann_resp = client
        .post(srv.http_url("/api/announcements"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-10a"],
            "body": "Öğretmenler odasında toplantı var.",
            "reply_type": "FreeText",
            "important": true,
            "quick_replies": null
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ann_resp.status(), StatusCode::CREATED);
    let ann_payload: Value = ann_resp.json().await.unwrap();
    let ann: AnnouncementSummary =
        serde_json::from_value(ann_payload["announcement"].clone()).unwrap();
    let deliveries: Vec<DeliveryRecord> =
        serde_json::from_value(ann_payload["deliveries"].clone()).unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].status, DeliveryStatus::Pending);
    assert!(!ann.quick_replies.is_empty());

    // UI AnnouncementCreated almalı
    match next_ui_event(&mut ui_ws).await {
        UiEvent::AnnouncementCreated(created) => assert_eq!(created.id, ann.id),
        other => panic!("AnnouncementCreated bekleniyordu, gelen: {other:?}"),
    }

    // Ajan ShowAnnouncement almalı
    match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::ShowAnnouncement {
            announcement_id,
            body,
            reply_type,
            important,
            quick_replies,
            timeout_secs,
        } => {
            assert_eq!(announcement_id, ann.id);
            assert_eq!(body, "Öğretmenler odasında toplantı var.");
            assert_eq!(reply_type, ReplyType::FreeText);
            assert!(important);
            assert!(!quick_replies.is_empty());
            assert_eq!(timeout_secs, 300);
        }
        other => panic!("ShowAnnouncement bekleniyordu, gelen: {other:?}"),
    }

    // 7. Ajan AnnouncementResult döner
    let result_msg = AgentToServer::AnnouncementResult {
        announcement_id: ann.id.clone(),
        status: DeliveryStatus::Replied,
        reply_text: Some("Geliyorum".to_string()),
        teacher_name: Some("Ali Hoca".to_string()),
        responded_at: "2026-12-29T12:10:00Z".to_string(),
    };
    agent_ws
        .send(Message::Text(
            serde_json::to_string(&result_msg).unwrap().into(),
        ))
        .await
        .unwrap();

    // UI DeliveryUpdated almalı
    match next_ui_event(&mut ui_ws).await {
        UiEvent::DeliveryUpdated(d) => {
            assert_eq!(d.announcement_id, ann.id);
            assert_eq!(d.board_id, "board-10a");
            assert_eq!(d.status, DeliveryStatus::Replied);
            assert_eq!(d.reply_text.as_deref(), Some("Geliyorum"));
            assert_eq!(d.teacher_name.as_deref(), Some("Ali Hoca"));
        }
        other => panic!("DeliveryUpdated bekleniyordu, gelen: {other:?}"),
    }

    // 8. GET /api/announcements/{id} güncel cevabı dönmeli
    let detail_resp = client
        .get(srv.http_url(&format!("/api/announcements/{}", ann.id)))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(detail_resp.status(), StatusCode::OK);
    let detail_val: Value = detail_resp.json().await.unwrap();
    let detail_deliveries: Vec<DeliveryRecord> =
        serde_json::from_value(detail_val["deliveries"].clone()).unwrap();
    assert_eq!(detail_deliveries[0].status, DeliveryStatus::Replied);
    assert_eq!(detail_deliveries[0].reply_text.as_deref(), Some("Geliyorum"));

    // Recent messages kontrolü
    let recent_resp = client
        .get(srv.http_url("/api/messages/recent"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(recent_resp.status(), StatusCode::OK);
    let recent: Vec<String> = recent_resp.json().await.unwrap();
    assert_eq!(recent, vec!["Öğretmenler odasında toplantı var."]);

    // 9. Ajan bağlantıyı kapattığında offline olmalı
    agent_ws.close(None).await.unwrap();
    match next_ui_event(&mut ui_ws).await {
        UiEvent::BoardUpdated(b) => {
            assert_eq!(b.id, "board-10a");
            assert!(!b.online);
        }
        other => panic!("Disconnect sonrası BoardUpdated bekleniyordu, gelen: {other:?}"),
    }
}

#[tokio::test]
async fn test_retry_unreachable_and_csv_export_bom_escaping() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    // 1. Önce ajan bağlanır, kayıt olur, sonra bağlantıyı keser (offline tahta oluşur)
    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req)
        .await
        .expect("Agent bağlanmalı");

    let register = AgentToServer::Register {
        board_id: "board-11b".to_string(),
        board_name: "11-B".to_string(),
        hostname: "etap-11b".to_string(),
        active_user: Some("zeynep".to_string()),
        is_locked: false,
        agent_version: "0.1.0".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&register).unwrap().into()))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws).await;
    agent_ws.close(None).await.unwrap();

    // Tahtanın offline işlenmesi için kısa bekleme
    for _ in 0..20 {
        let boards: Vec<BoardSummary> = client
            .get(srv.http_url("/api/boards"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if boards.iter().any(|b| b.id == "board-11b" && !b.online) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // 2. Offline tahtaya duyuru gönder -> Unreachable olmalı
    let ann_resp = client
        .post(srv.http_url("/api/announcements"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-11b"],
            "body": "Yoklama listesini gönderiniz.",
            "reply_type": "FreeText",
            "important": false,
            "quick_replies": ["Tamam"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ann_resp.status(), StatusCode::CREATED);
    let ann_val: Value = ann_resp.json().await.unwrap();
    let ann_id = ann_val["announcement"]["id"].as_str().unwrap().to_string();
    let deliveries: Vec<DeliveryRecord> =
        serde_json::from_value(ann_val["deliveries"].clone()).unwrap();
    assert_eq!(deliveries[0].status, DeliveryStatus::Unreachable);

    // 3. Ajan tekrar bağlanır ve Register gönderir
    let mut agent_req2 = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req2.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws2, _) = tokio_tungstenite::connect_async(agent_req2)
        .await
        .expect("Agent tekrar bağlanmalı");
    agent_ws2
        .send(Message::Text(serde_json::to_string(&register).unwrap().into()))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws2).await;

    // 4. Retry çağrısı yapılır -> ajan ShowAnnouncement almalı
    let retry_resp = client
        .post(srv.http_url(&format!("/api/announcements/{ann_id}/retry")))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(retry_resp.status(), StatusCode::OK);
    let retry_val: Value = retry_resp.json().await.unwrap();
    let retried: Vec<DeliveryRecord> =
        serde_json::from_value(retry_val["retried"].clone()).unwrap();
    assert_eq!(retried.len(), 1);
    assert_eq!(retried[0].board_id, "board-11b");
    assert_eq!(retried[0].status, DeliveryStatus::Pending);

    match next_server_to_agent(&mut agent_ws2).await {
        ServerToAgent::ShowAnnouncement {
            announcement_id, ..
        } => assert_eq!(announcement_id, ann_id),
        other => panic!("Retry sonrası ShowAnnouncement bekleniyordu, gelen: {other:?}"),
    }

    // 5. Ajan virgül, çift tırnak ve yeni satır içeren cevap gönderir
    let reply_with_specials = "Evet, \"listeyi\"\ngönderdim";
    let res_msg = AgentToServer::AnnouncementResult {
        announcement_id: ann_id.clone(),
        status: DeliveryStatus::Replied,
        reply_text: Some(reply_with_specials.to_string()),
        teacher_name: Some("Zeynep, Kaya".to_string()),
        responded_at: "2026-12-29T14:30:00Z".to_string(),
    };
    agent_ws2
        .send(Message::Text(serde_json::to_string(&res_msg).unwrap().into()))
        .await
        .unwrap();

    // DB'ye işlenmesini bekle
    for _ in 0..20 {
        let d: Value = client
            .get(srv.http_url(&format!("/api/announcements/{ann_id}")))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if d["deliveries"][0]["status"] == "Replied" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    // 6. CSV dışa aktarım kontrolü
    let csv_resp = client
        .get(srv.http_url(&format!("/api/announcements/{ann_id}/export.csv")))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(csv_resp.status(), StatusCode::OK);
    let ct = csv_resp
        .headers()
        .get(CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(ct.contains("text/csv"), "Content-Type: {ct}");
    assert!(ct.contains("charset=utf-8"), "Content-Type: {ct}");

    let cd = csv_resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(cd, format!("attachment; filename=\"duyuru-{ann_id}.csv\""));

    let bytes = csv_resp.bytes().await.unwrap();
    assert!(
        bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "CSV UTF-8 BOM ile başlamalı"
    );
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let without_bom = text.strip_prefix('\u{FEFF}').unwrap();
    assert!(
        without_bom.starts_with("Sınıf,Öğretmen,Durum,Cevap,Zaman\r\n"),
        "CSV başlığı hatalı: {without_bom:?}"
    );
    assert!(
        without_bom.contains(
            "11-B,\"Zeynep, Kaya\",Cevaplandı,\"Evet, \"\"listeyi\"\"\ngönderdim\",2026-12-29T14:30:00Z\r\n"
        ),
        "CSV RFC 4180 kaçışı hatalı: {without_bom:?}"
    );

    // 7. DELETE /api/boards/board-11b tahtayı siler ve geçmiş teslimatı korur
    let del_resp = client
        .delete(srv.http_url("/api/boards/board-11b"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);

    let del_again = client
        .delete(srv.http_url("/api/boards/board-11b"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(del_again.status(), StatusCode::NOT_FOUND);

    let after_del_ann: Value = client
        .get(srv.http_url(&format!("/api/announcements/{ann_id}")))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_del_ann["deliveries"][0]["board_name_snapshot"], "11-B");
}

#[tokio::test]
async fn test_duplicate_register_ignored_on_same_ws() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req)
        .await
        .expect("Agent bağlanmalı");

    // İlk Register geçerli
    let reg1 = AgentToServer::Register {
        board_id: "board-orig".to_string(),
        board_name: "10-A".to_string(),
        hostname: "etap-10a".to_string(),
        active_user: Some("ogretmen1".to_string()),
        is_locked: false,
        agent_version: "0.1.0".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&reg1).unwrap().into()))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws).await;

    // Aynı WS üzerinden farklı board_id ile ikinci Register yoksayılmalı
    let reg2 = AgentToServer::Register {
        board_id: "board-spoof".to_string(),
        board_name: "Sahte".to_string(),
        hostname: "spoof".to_string(),
        active_user: None,
        is_locked: false,
        agent_version: "0.1.0".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&reg2).unwrap().into()))
        .await
        .unwrap();

    // Kısa süre bekle ve sadece board-orig'in var olduğunu doğrula
    tokio::time::sleep(Duration::from_millis(80)).await;
    let boards: Vec<BoardSummary> = client
        .get(srv.http_url("/api/boards"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].id, "board-orig");
    assert!(boards[0].online);

    // Bağlantı kapanınca board-orig düzgünce offline olmalı
    agent_ws.close(None).await.unwrap();
    for _ in 0..20 {
        let boards: Vec<BoardSummary> = client
            .get(srv.http_url("/api/boards"))
            .header(COOKIE, &cookie)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if boards.iter().any(|b| b.id == "board-orig" && !b.online) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("board-orig bağlantı kapanınca offline olmadı");
}

#[tokio::test]
async fn test_send_to_agent_failure_marks_delivery_unreachable() {
    let db = Db::connect("sqlite::memory:").await.unwrap();
    db.upsert_board_on_register("board-dead", "12-C", "h-dead", "10.0.0.5", None, false, "0.1.0")
        .await
        .unwrap();

    let config = Config {
        bind_addr: "127.0.0.1:0".to_string(),
        database_url: "sqlite::memory:".to_string(),
        agent_token: "test-token".to_string(),
        admin_user: "admin".to_string(),
        admin_password: "secret".to_string(),
        cookie_secure: false,
        updates_dir: std::path::PathBuf::from("updates"),
    };
    let state = Arc::new(AppState::new(db, config));

    // Receiver'ı hemen düşürülen (dead) bir kanal kaydet: is_board_online() == true ama send_to_agent() == false
    let (dead_tx, dead_rx) = tokio::sync::mpsc::unbounded_channel();
    drop(dead_rx);
    state
        .register_agent("board-dead".to_string(), uuid::Uuid::new_v4(), dead_tx)
        .await;

    let app = server::build_router(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let client = reqwest::Client::new();
    let login_resp = client
        .post(format!("http://{addr}/api/login"))
        .json(&json!({ "username": "admin", "password": "secret" }))
        .send()
        .await
        .unwrap();
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 1. create_announcement sırasında send_to_agent false dönerse teslimat Unreachable olmalı
    let create_resp = client
        .post(format!("http://{addr}/api/announcements"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-dead"],
            "body": "TOCTOU testi",
            "reply_type": "AckOnly",
            "important": false,
            "quick_replies": null
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), StatusCode::CREATED);
    let create_val: Value = create_resp.json().await.unwrap();
    let ann_id = create_val["announcement"]["id"].as_str().unwrap().to_string();
    let deliveries: Vec<DeliveryRecord> =
        serde_json::from_value(create_val["deliveries"].clone()).unwrap();
    assert_eq!(deliveries[0].status, DeliveryStatus::Unreachable);

    // 2. retry_announcement sırasında da send_to_agent false dönerse Unreachable'a geri dönmeli
    let retry_resp = client
        .post(format!("http://{addr}/api/announcements/{ann_id}/retry"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(retry_resp.status(), StatusCode::OK);

    let detail_val: Value = client
        .get(format!("http://{addr}/api/announcements/{ann_id}"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail_val["deliveries"][0]["status"], "Unreachable");
}

#[tokio::test]
async fn test_voice_broadcast_and_stop() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();

    // 1. Oturumsuz /ws/voice reddedilmeli (HTTP 401)
    let unauth_err = tokio_tungstenite::connect_async(srv.ws_url("/ws/voice"))
        .await
        .expect_err("oturumsuz /ws/voice bağlantısı reddedilmeli");
    let err_str = unauth_err.to_string();
    assert!(
        err_str.contains("401"),
        "401 Unauthorized bekleniyordu, gelen: {err_str}"
    );

    let login_resp = client
        .post(srv.http_url("/api/login"))
        .json(&json!({
            "username": srv.admin_user,
            "password": srv.admin_password,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(login_resp.status(), StatusCode::OK);
    let cookie = login_resp
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_string();

    // 2. Bir tahta ajanı bağlansın
    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req).await.unwrap();
    let reg = AgentToServer::Register {
        board_id: "board-voice-1".to_string(),
        board_name: "9-A".to_string(),
        hostname: "etap-9a".to_string(),
        active_user: None,
        is_locked: false,
        agent_version: "0.2.0".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&reg).unwrap().into()))
        .await
        .unwrap();
    // Registered yanıtını tüket
    let _ = agent_ws.next().await.unwrap().unwrap();

    // 3. Yönetici /ws/voice bağlantısı açsın ve Start + PCM16 göndersin
    let mut voice_req = srv.ws_url("/ws/voice").into_client_request().unwrap();
    voice_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    let (mut voice_ws, _) = tokio_tungstenite::connect_async(voice_req).await.unwrap();

    voice_ws
        .send(Message::Text(
            json!({
                "type": "Start",
                "board_ids": ["board-voice-1"],
                "sample_rate": 16000,
                "chime": true
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    // Started yanıtı
    let started_msg = voice_ws.next().await.unwrap().unwrap();
    let started_json: Value = serde_json::from_str(started_msg.to_text().unwrap()).unwrap();
    assert_eq!(started_json["type"], "Started");
    let session_id = started_json["session_id"].as_str().unwrap().to_string();

    // Ajan VoiceStart almalı
    let agent_start = agent_ws.next().await.unwrap().unwrap();
    let parsed_start: ServerToAgent =
        serde_json::from_str(agent_start.to_text().unwrap()).unwrap();
    assert_eq!(
        parsed_start,
        ServerToAgent::VoiceStart {
            session_id: session_id.clone(),
            sample_rate: 16_000,
            channels: 1,
            chime: true,
            playback_mode: protocol::AudioPlaybackMode::AutoPlay,
            title: Some("Canlı Anons — admin".to_string()),
        }
    );

    // Binary PCM16 gönder -> ajan Binary olarak almalı
    let pcm_sample: Vec<u8> = vec![0x01, 0x02, 0x03, 0x04, 0x05, 0x06];
    voice_ws
        .send(Message::Binary(pcm_sample.clone().into()))
        .await
        .unwrap();
    let agent_bin = agent_ws.next().await.unwrap().unwrap();
    assert_eq!(agent_bin.into_data().as_ref(), pcm_sample.as_slice());

    // 4. GET /api/voice/status aktif dönmeli
    let status_val: Value = client
        .get(srv.http_url("/api/voice/status"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status_val["active"], true);

    // 5. POST /api/voice/stop anonsu kesmeli ve ajana VoiceStop gitmeli
    let stop_val: Value = client
        .post(srv.http_url("/api/voice/stop"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stop_val["active"], false);

    let mut got_stop = false;
    for _ in 0..4 {
        let agent_msg = agent_ws.next().await.unwrap().unwrap();
        let parsed: ServerToAgent = serde_json::from_str(agent_msg.to_text().unwrap()).unwrap();
        if parsed == (ServerToAgent::VoiceStop { session_id: session_id.clone() }) {
            got_stop = true;
            break;
        }
    }
    assert!(got_stop, "Ajana VoiceStop ulaşmalı");
}

#[tokio::test]
async fn test_voice_player_mode_live_and_recording() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req).await.unwrap();
    let reg = AgentToServer::Register {
        board_id: "board-vplayer".to_string(),
        board_name: "10-P".to_string(),
        hostname: "etap-10p".to_string(),
        active_user: Some("etapadmin".to_string()),
        is_locked: false,
        agent_version: "0.5.14".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&reg).unwrap().into()))
        .await
        .unwrap();
    let _ = agent_ws.next().await.unwrap().unwrap(); // Registered

    // 1. Canlı anons player modu
    let mut voice_req = srv.ws_url("/ws/voice").into_client_request().unwrap();
    voice_req
        .headers_mut()
        .insert(COOKIE, HeaderValue::from_str(&cookie).unwrap());
    let (mut voice_ws, _) = tokio_tungstenite::connect_async(voice_req).await.unwrap();
    voice_ws
        .send(Message::Text(
            json!({
                "type": "Start",
                "board_ids": ["board-vplayer"],
                "sample_rate": 16000,
                "chime": true,
                "playback_mode": "player"
            })
            .to_string()
            .into(),
        ))
        .await
        .unwrap();

    let started: Value =
        serde_json::from_str(voice_ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(started["type"], "Started");

    let agent_start: ServerToAgent =
        serde_json::from_str(agent_ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    match agent_start {
        ServerToAgent::VoiceStart {
            playback_mode,
            title,
            ..
        } => {
            assert_eq!(playback_mode, protocol::AudioPlaybackMode::Player);
            assert!(title.is_some());
        }
        other => panic!("VoiceStart bekleniyordu, gelen: {other:?}"),
    }

    // 2. Ses kaydı upload + player modu (aktif canlı anonsu da keser -> önce VoiceStop gelir)
    let mut wav = Vec::with_capacity(48);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&40u32.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&32000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&4u32.to_le_bytes());
    wav.extend_from_slice(&[0u8; 4]);

    let rec_resp = client
        .post(srv.http_url(
            "/api/voice/recordings?board_ids=board-vplayer&chime=true&playback_mode=player&name=Deneme",
        ))
        .header(COOKIE, &cookie)
        .header("content-type", "audio/wav")
        .body(wav)
        .send()
        .await
        .unwrap();
    assert_eq!(rec_resp.status(), StatusCode::CREATED);
    let rec_val: Value = rec_resp.json().await.unwrap();
    let clip_id = rec_val["clip"]["id"].as_str().unwrap().to_string();

    // Önce VoiceStop sonra PlayAudioClip gelmeli
    let mut got_clip = false;
    for _ in 0..3 {
        let msg: ServerToAgent =
            serde_json::from_str(agent_ws.next().await.unwrap().unwrap().to_text().unwrap())
                .unwrap();
        if let ServerToAgent::PlayAudioClip {
            playback_mode,
            title,
            ..
        } = msg
        {
            assert_eq!(playback_mode, protocol::AudioPlaybackMode::Player);
            assert_eq!(title.as_deref(), Some("Deneme"));
            got_clip = true;
            break;
        }
    }
    assert!(got_clip, "Ajana PlayAudioClip(Player) ulaşmalı");

    // 3. Kayıtlı sesi tekrar oynat (player modu)
    let replay_resp = client
        .post(srv.http_url(&format!("/api/voice/recordings/{clip_id}/play")))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-vplayer"],
            "chime": false,
            "playback_mode": "player"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay_resp.status(), StatusCode::OK);
    let replay_msg: ServerToAgent =
        serde_json::from_str(agent_ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    match replay_msg {
        ServerToAgent::PlayAudioClip {
            playback_mode,
            chime,
            ..
        } => {
            assert_eq!(playback_mode, protocol::AudioPlaybackMode::Player);
            assert!(!chime);
        }
        other => panic!("PlayAudioClip bekleniyordu, gelen: {other:?}"),
    }

    // 4. Ses kaydını sil -> 200 OK, ikinci kez silince 404 Not Found
    let del_resp = client
        .delete(srv.http_url(&format!("/api/voice/recordings/{clip_id}")))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::OK);

    let del_again = client
        .delete(srv.http_url(&format!("/api/voice/recordings/{clip_id}")))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(del_again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_board_network_register_preserves_manual_mac_and_patch_validates() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req).await.unwrap();
    let reg = AgentToServer::Register {
        board_id: "board-net-1".to_string(),
        board_name: "10-C".to_string(),
        hostname: "etap-10c".to_string(),
        active_user: None,
        is_locked: false,
        agent_version: "0.5.4".to_string(),
        mac_address: None,
        broadcast_ip: None,
        subnet_cidr: None,
    };
    agent_ws
        .send(Message::Text(serde_json::to_string(&reg).unwrap().into()))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws).await;

    // 1. Geçersiz MAC -> 400 Bad Request
    let bad_resp = client
        .patch(srv.http_url("/api/boards/board-net-1/network"))
        .header(COOKIE, &cookie)
        .json(&json!({ "mac_address": "ZZ:11:22" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_resp.status(), StatusCode::BAD_REQUEST);

    // 2. Geçerli MAC ve broadcast -> 200 OK ve normalize edilmiş değer
    let ok_resp = client
        .patch(srv.http_url("/api/boards/board-net-1/network"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "mac_address": "aa-bb-cc-dd-ee-ff",
            "broadcast_ip": "192.168.10.255",
            "subnet_cidr": "192.168.10.0/24"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(ok_resp.status(), StatusCode::OK);
    let updated: BoardSummary = ok_resp.json().await.unwrap();
    assert_eq!(updated.mac_address.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
    assert_eq!(updated.broadcast_ip.as_deref(), Some("192.168.10.255"));
    assert_eq!(updated.subnet_cidr.as_deref(), Some("192.168.10.0/24"));

    // 3. Ajan mac_address: None ile tekrar bağlandığında elle girilen değer korunmalı
    drop(agent_ws);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let mut agent_req2 = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req2.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws2, _) = tokio_tungstenite::connect_async(agent_req2).await.unwrap();
    agent_ws2
        .send(Message::Text(serde_json::to_string(&reg).unwrap().into()))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws2).await;

    let boards: Vec<BoardSummary> = client
        .get(srv.http_url("/api/boards"))
        .header(COOKIE, &cookie)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let found = boards.iter().find(|b| b.id == "board-net-1").unwrap();
    assert_eq!(found.mac_address.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
    assert_eq!(found.broadcast_ip.as_deref(), Some("192.168.10.255"));
}

#[tokio::test]
async fn test_wol_uses_online_relay_in_same_vlan_and_handles_missing_mac() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    // UI WS bağlantısı aç
    let mut ui_req = srv.ws_url("/ws/ui").into_client_request().unwrap();
    ui_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    let (mut ui_ws, _) = tokio_tungstenite::connect_async(ui_req).await.unwrap();

    // 1. Aynı VLAN'da çevrimiçi röle tahta
    let mut relay_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    relay_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut relay_ws, _) = tokio_tungstenite::connect_async(relay_req).await.unwrap();
    relay_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::Register {
                board_id: "board-relay".to_string(),
                board_name: "Röle 10-A".to_string(),
                hostname: "etap-relay".to_string(),
                active_user: None,
                is_locked: false,
                agent_version: "0.5.5".to_string(),
                mac_address: Some("11:22:33:44:55:66".to_string()),
                broadcast_ip: Some("10.20.30.255".to_string()),
                subnet_cidr: Some("10.20.30.0/24".to_string()),
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut relay_ws).await; // Registered
    let _ = next_server_to_agent(&mut relay_ws).await; // SignageSync

    // 2. Aynı VLAN'da hedef tahta -> bağlanıp sonra kapansın
    let mut target_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    target_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut target_ws, _) = tokio_tungstenite::connect_async(target_req).await.unwrap();
    target_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::Register {
                board_id: "board-target".to_string(),
                board_name: "Hedef 10-B".to_string(),
                hostname: "etap-target".to_string(),
                active_user: None,
                is_locked: false,
                agent_version: "0.5.5".to_string(),
                mac_address: Some("AA:BB:CC:DD:EE:FF".to_string()),
                broadcast_ip: Some("10.20.30.255".to_string()),
                subnet_cidr: Some("10.20.30.0/24".to_string()),
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut target_ws).await;
    drop(target_ws);
    tokio::time::sleep(Duration::from_millis(60)).await;

    // 3. WoL gönder
    let resp = client
        .post(srv.http_url("/api/boards/wol"))
        .header(COOKIE, &cookie)
        .json(&json!({ "board_ids": ["board-target"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    let res0 = &body["results"][0];
    assert_eq!(res0["board_id"], "board-target");
    assert_eq!(res0["relay_board_id"], "board-relay");

    // 4. Röle ajan SendWol mesajını almalı
    let msg = next_server_to_agent(&mut relay_ws).await;
    let request_id = match msg {
        ServerToAgent::SendWol {
            request_id,
            target_board_id,
            mac_address,
            broadcast_ip,
        } => {
            assert_eq!(target_board_id, "board-target");
            assert_eq!(mac_address, "AA:BB:CC:DD:EE:FF");
            assert_eq!(broadcast_ip.as_deref(), Some("10.20.30.255"));
            request_id
        }
        other => panic!("SendWol bekleniyordu, gelen: {other:?}"),
    };

    // 5. Röle ajan sonucu döndüğünde UI WS WolResultUpdated almalı
    relay_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::WolRelayResult {
                request_id,
                target_board_id: "board-target".to_string(),
                ok: true,
                error: None,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();

    let mut saw_relay_ok = false;
    for _ in 0..8 {
        let ev = next_ui_event(&mut ui_ws).await;
        if let UiEvent::WolResultUpdated(w) = ev {
            if w.board_id == "board-target" && w.relay_ok == Some(true) {
                saw_relay_ok = true;
                break;
            }
        }
    }
    assert!(saw_relay_ok, "UI WolResultUpdated (relay_ok=true) olayı almalı");
}

#[tokio::test]
async fn test_device_control_dispatch_and_result_broadcast() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    let mut ui_req = srv.ws_url("/ws/ui").into_client_request().unwrap();
    ui_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    let (mut ui_ws, _) = tokio_tungstenite::connect_async(ui_req).await.unwrap();

    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req).await.unwrap();
    agent_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::Register {
                board_id: "board-ctrl-1".to_string(),
                board_name: "11-A".to_string(),
                hostname: "etap-11a".to_string(),
                active_user: Some("ogretmen".to_string()),
                is_locked: false,
                agent_version: "0.5.5".to_string(),
                mac_address: None,
                broadcast_ip: None,
                subnet_cidr: None,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws).await; // Registered
    let _ = next_server_to_agent(&mut agent_ws).await; // SignageSync

    // 1. Geçersiz gecikme süresi -> 400
    let bad = client
        .post(srv.http_url("/api/boards/control"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-ctrl-1"],
            "action": "shutdown",
            "delay_secs": 5000
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // 2. Çevrimiçi + çevrimdışı karma gönderim
    let resp = client
        .post(srv.http_url("/api/boards/control"))
        .header(COOKIE, &cookie)
        .json(&json!({
            "board_ids": ["board-ctrl-1", "board-offline-x"],
            "action": "shutdown",
            "delay_secs": 30,
            "message": "Ders bitti"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["sent_boards"], json!(["board-ctrl-1"]));
    assert_eq!(body["offline_boards"], json!(["board-offline-x"]));

    // 3. Ajan DeviceControl almalı ve sonuç dönmeli
    let cmd_id = match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::DeviceControl {
            command_id,
            action,
            delay_secs,
            message,
        } => {
            assert_eq!(action, protocol::DeviceControlAction::Shutdown);
            assert_eq!(delay_secs, 30);
            assert_eq!(message.as_deref(), Some("Ders bitti"));
            command_id
        }
        other => panic!("DeviceControl bekleniyordu: {other:?}"),
    };

    agent_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::DeviceControlResult {
                command_id: cmd_id.clone(),
                action: protocol::DeviceControlAction::Shutdown,
                ok: true,
                error: None,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();

    let mut saw_ok = false;
    for _ in 0..8 {
        if let UiEvent::DeviceControlUpdated(st) = next_ui_event(&mut ui_ws).await {
            if st.command_id == cmd_id && st.board_id == "board-ctrl-1" && st.ok {
                saw_ok = true;
                break;
            }
        }
    }
    assert!(saw_ok, "UI DeviceControlUpdated olayı almalı");
}

#[tokio::test]
async fn test_vnc_session_binary_bridge_and_single_use() {
    let srv = TestServer::start().await;
    let client = reqwest::Client::new();
    let cookie = srv.login_and_get_cookie(&client).await;

    // 1. Çevrimiçi tahta kaydet
    let mut agent_req = srv.ws_url("/ws/agent").into_client_request().unwrap();
    agent_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_ws, _) = tokio_tungstenite::connect_async(agent_req).await.unwrap();
    agent_ws
        .send(Message::Text(
            serde_json::to_string(&AgentToServer::Register {
                board_id: "board-vnc-1".to_string(),
                board_name: "12-A".to_string(),
                hostname: "etap-12a".to_string(),
                active_user: Some("ogretmen".to_string()),
                is_locked: false,
                agent_version: "0.5.5".to_string(),
                mac_address: None,
                broadcast_ip: None,
                subnet_cidr: None,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let _ = next_server_to_agent(&mut agent_ws).await; // Registered
    let _ = next_server_to_agent(&mut agent_ws).await; // SignageSync

    // 2. VNC oturumu oluştur
    let resp = client
        .post(srv.http_url("/api/boards/board-vnc-1/vnc/session"))
        .header(COOKIE, &cookie)
        .json(&json!({ "view_only": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    let session_id = body["session_id"].as_str().unwrap().to_string();
    assert!(body["url"].as_str().unwrap().contains(&session_id));

    // Ajan StartVnc almalı
    match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::StartVnc {
            session_id: sid,
            view_only,
        } => {
            assert_eq!(sid, session_id);
            assert!(!view_only);
        }
        other => panic!("StartVnc bekleniyordu: {other:?}"),
    }

    // 3. UI ve Ajan tünel WS bağlantılarını aç
    let mut ui_vnc_req = srv
        .ws_url(&format!("/ws/vnc-ui/{session_id}"))
        .into_client_request()
        .unwrap();
    ui_vnc_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    let (mut ui_vnc_ws, _) = tokio_tungstenite::connect_async(ui_vnc_req).await.unwrap();

    let mut agent_vnc_req = srv
        .ws_url(&format!("/ws/vnc-agent/{session_id}"))
        .into_client_request()
        .unwrap();
    agent_vnc_req.headers_mut().insert(
        "Authorization",
        HeaderValue::from_str(&format!("Bearer {}", srv.agent_token)).unwrap(),
    );
    let (mut agent_vnc_ws, _) = tokio_tungstenite::connect_async(agent_vnc_req)
        .await
        .unwrap();

    // 4. Çift yönlü ikili RFB veri akışı doğrula
    agent_vnc_ws
        .send(Message::Binary(b"RFB 003.008\n".to_vec().into()))
        .await
        .unwrap();
    let from_agent = timeout(Duration::from_secs(3), ui_vnc_ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(from_agent.into_data().as_ref(), b"RFB 003.008\n");

    ui_vnc_ws
        .send(Message::Binary(b"CLIENT_KEY_EVENT".to_vec().into()))
        .await
        .unwrap();
    let from_ui = timeout(Duration::from_secs(3), agent_vnc_ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(from_ui.into_data().as_ref(), b"CLIENT_KEY_EVENT");

    // 5. Aynı session_id ile ikinci UI bağlantısı reddedilmeli (410 Gone)
    let mut dup_req = srv
        .ws_url(&format!("/ws/vnc-ui/{session_id}"))
        .into_client_request()
        .unwrap();
    dup_req
        .headers_mut()
        .insert("Cookie", HeaderValue::from_str(&cookie).unwrap());
    assert!(tokio_tungstenite::connect_async(dup_req).await.is_err());

    // 6. UI kapandığında ajana StopVnc gitmeli
    let _ = ui_vnc_ws.close(None).await;
    match next_server_to_agent(&mut agent_ws).await {
        ServerToAgent::StopVnc { session_id: sid } => assert_eq!(sid, session_id),
        other => panic!("StopVnc bekleniyordu: {other:?}"),
    }
}
