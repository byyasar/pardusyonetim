//! Gömülü Türkçe Web Paneli statik dosya sunucusu (`rust-embed`).

use axum::body::Body;
use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
use axum::http::{HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rust_embed::RustEmbed;
use serde_json::json;

#[derive(RustEmbed)]
#[folder = "web/"]
struct WebAssets;

/// Gömülü web paneli dosyalarını sunar; `/api/*` ve `/ws/*` yollarını asla gölgelemez.
pub async fn static_handler(uri: Uri) -> Response {
    let raw_path = uri.path();

    if raw_path == "/api"
        || raw_path.starts_with("/api/")
        || raw_path == "/ws"
        || raw_path.starts_with("/ws/")
    {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "İstenen uç nokta bulunamadı." })),
        )
            .into_response();
    }

    if is_unsafe_path(raw_path) {
        return (StatusCode::NOT_FOUND, "Sayfa bulunamadı.").into_response();
    }

    let asset_path = if raw_path == "/" || raw_path.is_empty() {
        "index.html"
    } else {
        raw_path.trim_start_matches('/')
    };

    match WebAssets::get(asset_path) {
        Some(content) => {
            let mime = mime_guess::from_path(asset_path).first_or_octet_stream();
            let content_type = match mime.essence_str() {
                "text/html" => "text/html; charset=utf-8".to_string(),
                "text/css" => "text/css; charset=utf-8".to_string(),
                "application/javascript" | "text/javascript" => {
                    "text/javascript; charset=utf-8".to_string()
                }
                "application/json" => "application/json; charset=utf-8".to_string(),
                other => other.to_string(),
            };

            let mut response = Response::builder().status(StatusCode::OK);
            if let Ok(ct_val) = HeaderValue::from_str(&content_type) {
                response = response.header(CONTENT_TYPE, ct_val);
            }
            response = response
                .header(CACHE_CONTROL, HeaderValue::from_static("no-cache"))
                .header(
                    "X-Content-Type-Options",
                    HeaderValue::from_static("nosniff"),
                )
                .header("X-Frame-Options", HeaderValue::from_static("DENY"));

            response
                .body(Body::from(content.data.into_owned()))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        None => (StatusCode::NOT_FOUND, "Sayfa bulunamadı.").into_response(),
    }
}

fn is_unsafe_path(path: &str) -> bool {
    path.contains("..") || path.contains('\\')
}

#[cfg(test)]
mod tests {
    use super::is_unsafe_path;

    #[test]
    fn test_is_unsafe_path_rejects_traversal_and_backslash() {
        assert!(is_unsafe_path("/../Cargo.toml"));
        assert!(is_unsafe_path("/a/..%2fb"));
        assert!(is_unsafe_path("/a\\b"));
        assert!(!is_unsafe_path("/"));
        assert!(!is_unsafe_path("/app.js"));
        assert!(!is_unsafe_path("/styles.css"));
    }
}
