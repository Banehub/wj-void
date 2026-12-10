//! E2E-ish tests for `GET /api/version` and the tolerant release-info parser.
//! No database needed: the route only reads a JSON file from disk.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt;
use tower::ServiceExt;
use void_server::{
    app::build_router, config::Config, ratelimit::RateLimiter, version::parse_release_info,
};

fn state_with(release_info_path: &str) -> void_server::app::AppState {
    let mut m = HashMap::new();
    if !release_info_path.is_empty() {
        m.insert(
            "VOID_RELEASE_INFO".to_string(),
            release_info_path.to_string(),
        );
    }
    void_server::app::AppState {
        config: Config::from_map(&m),
        pool: None,
        limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(600))),
        registry: Arc::new(void_server::ws::ConnRegistry::default()),
    }
}

async fn get_version(state: void_server::app::AppState) -> String {
    let res = build_router(state)
        .oneshot(
            axum::http::Request::builder()
                .uri("/api/version")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), axum::http::StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8_lossy(&body).to_string()
}

fn temp_file(name: &str, contents: Option<&str>) -> String {
    let path = std::env::temp_dir()
        .join(format!("void-version-{name}-{}.json", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .to_string();
    if let Some(contents) = contents {
        std::fs::write(&path, contents).expect("write temp file");
    }
    path
}

#[tokio::test]
async fn version_returns_nulls_when_file_absent() {
    let missing = std::env::temp_dir()
        .join(format!("void-version-absent-{}.json", uuid::Uuid::new_v4()))
        .to_string_lossy()
        .to_string();
    let body = get_version(state_with(&missing)).await;
    let value: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
    assert_eq!(value["client_version"], serde_json::Value::Null);
    assert_eq!(value["download_url"], serde_json::Value::Null);
}

#[tokio::test]
async fn version_tolerates_malformed_file() {
    let path = temp_file("malformed", Some("{{{not json"));
    let body = get_version(state_with(&path)).await;
    let value: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
    assert_eq!(value["client_version"], serde_json::Value::Null);
    std::fs::remove_file(&path).ok();
}

#[tokio::test]
async fn version_returns_values_when_file_present() {
    let path = temp_file(
        "present",
        Some(r#"{"client_version":"0.2.0","download_url":"https://void.devcrafthouse.com/dl"}"#),
    );
    let body = get_version(state_with(&path)).await;
    let value: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
    assert_eq!(value["client_version"], serde_json::json!("0.2.0"));
    assert_eq!(
        value["download_url"],
        serde_json::json!("https://void.devcrafthouse.com/dl")
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn parse_release_info_handles_valid_malformed_and_empty() {
    let ok = parse_release_info(r#"{"client_version":"1.2.3"}"#).expect("valid JSON parses");
    assert_eq!(ok.client_version.as_deref(), Some("1.2.3"));
    assert!(ok.download_url.is_none());

    assert!(
        parse_release_info("not json at all").is_err(),
        "malformed is an error"
    );
    assert!(parse_release_info("").is_err(), "empty is an error");
}

#[test]
fn default_release_info_path_is_the_vps_location() {
    let c = Config::from_map(&HashMap::new());
    assert_eq!(c.release_info_path, "/opt/void/release-info.json");
}
