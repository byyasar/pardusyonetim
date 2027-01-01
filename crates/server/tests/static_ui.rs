use reqwest::header::CONTENT_TYPE;
use reqwest::StatusCode;
use server::config::Config;
use server::db::Db;
use server::state::AppState;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;

async fn start_test_server() -> SocketAddr {
    let db = Db::connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite bağlanmalı");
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
    let app = server::build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener bind edilmeli");
    let addr = listener.local_addr().expect("local_addr alınmalı");

    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("test sunucusu çalışmalı");
    });

    addr
}

#[tokio::test]
async fn test_embedded_web_ui_assets_served() {
    let addr = start_test_server().await;
    let client = reqwest::Client::new();

    // GET / -> 200 OK, text/html, içinde "ETAP MYS" geçmeli
    let index_resp = client
        .get(format!("http://{addr}/"))
        .send()
        .await
        .expect("GET / isteği gönderilmeli");
    assert_eq!(index_resp.status(), StatusCode::OK);
    let index_ct = index_resp
        .headers()
        .get(CONTENT_TYPE)
        .expect("Content-Type başlığı olmalı")
        .to_str()
        .unwrap()
        .to_lowercase();
    assert!(
        index_ct.contains("text/html"),
        "GET / Content-Type text/html olmalı, gelen: {index_ct}"
    );
    let index_body = index_resp.text().await.unwrap();
    assert!(
        index_body.contains("ETAP MYS"),
        "index.html içinde 'ETAP MYS' geçmeli"
    );

    // GET /app.js -> 200 OK, javascript
    let js_resp = client
        .get(format!("http://{addr}/app.js"))
        .send()
        .await
        .expect("GET /app.js isteği gönderilmeli");
    assert_eq!(js_resp.status(), StatusCode::OK);
    let js_ct = js_resp
        .headers()
        .get(CONTENT_TYPE)
        .expect("app.js Content-Type başlığı olmalı")
        .to_str()
        .unwrap()
        .to_lowercase();
    assert!(
        js_ct.contains("javascript"),
        "GET /app.js Content-Type javascript içermeli, gelen: {js_ct}"
    );
    let js_body = js_resp.text().await.unwrap();
    assert!(!js_body.trim().is_empty(), "app.js boş olmamalı");

    // GET /styles.css -> 200 OK, text/css
    let css_resp = client
        .get(format!("http://{addr}/styles.css"))
        .send()
        .await
        .expect("GET /styles.css isteği gönderilmeli");
    assert_eq!(css_resp.status(), StatusCode::OK);
    let css_ct = css_resp
        .headers()
        .get(CONTENT_TYPE)
        .expect("styles.css Content-Type başlığı olmalı")
        .to_str()
        .unwrap()
        .to_lowercase();
    assert!(
        css_ct.contains("text/css"),
        "GET /styles.css Content-Type text/css olmalı, gelen: {css_ct}"
    );
    let css_body = css_resp.text().await.unwrap();
    assert!(!css_body.trim().is_empty(), "styles.css boş olmamalı");
}

#[tokio::test]
async fn test_static_fallback_does_not_shadow_api_or_ws() {
    let addr = start_test_server().await;
    let client = reqwest::Client::new();

    let api_404 = client
        .get(format!("http://{addr}/api/bilinmeyen-uc-nokta"))
        .send()
        .await
        .unwrap();
    assert_eq!(api_404.status(), StatusCode::NOT_FOUND);
    let api_ct = api_404
        .headers()
        .get(CONTENT_TYPE)
        .map(|v| v.to_str().unwrap_or("").to_lowercase())
        .unwrap_or_default();
    assert!(
        !api_ct.contains("text/html"),
        "Bilinmeyen /api yolu HTML dönmemeli, gelen: {api_ct}"
    );

    let ws_404 = client
        .get(format!("http://{addr}/ws/bilinmeyen"))
        .send()
        .await
        .unwrap();
    assert_eq!(ws_404.status(), StatusCode::NOT_FOUND);

    let missing_file = client
        .get(format!("http://{addr}/olmayan-dosya.xyz"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_file.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_static_security_headers_and_path_traversal_rejected() {
    let addr = start_test_server().await;
    let client = reqwest::Client::new();

    let resp = client
        .get(format!("http://{addr}/"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        resp.headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );

    // Path traversal içeren yollar 404 dönmeli
    let traversal = client
        .get(format!("http://{addr}/..%2fCargo.toml"))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), StatusCode::NOT_FOUND);

    let encoded_backslash = client
        .get(format!("http://{addr}/app%5c..%5cindex.html"))
        .send()
        .await
        .unwrap();
    assert_eq!(encoded_backslash.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_vnc_static_assets_are_embedded_and_served() {
    let addr = start_test_server().await;
    let client = reqwest::Client::new();

    let vnc_html = client
        .get(format!("http://{addr}/vnc.html"))
        .send()
        .await
        .unwrap();
    assert_eq!(vnc_html.status(), StatusCode::OK);
    let html_body = vnc_html.text().await.unwrap();
    assert!(html_body.contains("ETAP MYS"));
    assert!(html_body.contains("/vnc.js"));

    let vnc_js = client
        .get(format!("http://{addr}/vnc.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(vnc_js.status(), StatusCode::OK);
    let js_body = vnc_js.text().await.unwrap();
    assert!(js_body.contains("/ws/vnc-ui/"));
    assert!(js_body.contains("RFB"));

    let rfb_js = client
        .get(format!("http://{addr}/vendor/novnc/core/rfb.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(rfb_js.status(), StatusCode::OK);
    let rfb_ct = rfb_js
        .headers()
        .get(CONTENT_TYPE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_lowercase();
    assert!(rfb_ct.contains("javascript"));

    let pako_inflate = client
        .get(format!(
            "http://{addr}/vendor/novnc/vendor/pako/lib/zlib/inflate.js"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(pako_inflate.status(), StatusCode::OK);

    let index_body = client
        .get(format!("http://{addr}/"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(index_body.contains("device-control-modal"));
    assert!(index_body.contains("bulk-wol-btn"));
    assert!(index_body.contains("app-sidebar"));
    assert!(index_body.contains("devices-column"));
    assert!(index_body.contains("board-search-input"));
    assert!(index_body.contains("theme-toggle-btn"));
    assert!(index_body.contains("page-messages"));
    assert!(index_body.contains("page-power"));
    assert!(index_body.contains("power-vnc-btn"));
}
