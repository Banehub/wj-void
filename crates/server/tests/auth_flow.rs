//! Gated end-to-end auth tests against a real MySQL.
//! Skips cleanly when VOID_TEST_DATABASE_URL is unset.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use void_server::{app::AppState, auth, config::Config, ratelimit::RateLimiter};

async fn maybe_pool() -> Option<sqlx::MySqlPool> {
    match std::env::var("VOID_TEST_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => {
            let pool = sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(3)
                .connect(&url)
                .await
                .expect("connect to test database");
            // Migrations are lock-guarded, so parallel suites racing here is safe.
            sqlx::migrate!("./migrations")
                .run(&pool)
                .await
                .expect("apply migrations");
            Some(pool)
        }
        _ => {
            eprintln!("SKIP: VOID_TEST_DATABASE_URL unset");
            None
        }
    }
}

fn state_with(pool: Option<sqlx::MySqlPool>, max_attempts: u32) -> AppState {
    let mut map = HashMap::new();
    if let Ok(url) = std::env::var("VOID_TEST_DATABASE_URL") {
        if !url.trim().is_empty() {
            map.insert("DATABASE_URL".to_string(), url);
        }
    }
    AppState {
        config: Config::from_map(&map),
        pool,
        limiter: Arc::new(RateLimiter::new(max_attempts, Duration::from_secs(600))),
        registry: Arc::new(void_server::ws::ConnRegistry::default()),
    }
}

fn json_request(uri: &str, body: Value, bearer: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    builder.body(Body::from(body.to_string())).unwrap()
}

async fn post(app: Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn unique_username(prefix: &str) -> String {
    format!("{prefix}{}", &uuid::Uuid::new_v4().to_string()[..8])
}

#[tokio::test]
async fn register_returns_token_and_user() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let username = unique_username("reg");
    let (status, body) = post(
        void_server::app::build_router(state_with(Some(pool.clone()), 30)),
        json_request(
            "/api/register",
            json!({ "username": username.to_uppercase(), "password": "hunter2hunter2" }),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let token = body["token"].as_str().expect("token in body");
    assert_eq!(token.len(), 64);
    assert_eq!(
        body["user"]["username"], username,
        "usernames stored lowercase"
    );
    // The issued token resolves to the user.
    let user = auth::resolve_session(&pool, token).await;
    assert!(user.is_some(), "token must resolve to a session");
    assert_eq!(user.unwrap().username, username);
}

#[tokio::test]
async fn duplicate_username_conflicts() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let username = unique_username("dup");
    let app = void_server::app::build_router(state_with(Some(pool.clone()), 30));
    let body = json!({ "username": username, "password": "hunter2hunter2" });
    let (first, _) = post(
        app.clone(),
        json_request("/api/register", body.clone(), None),
    )
    .await;
    assert_eq!(first, StatusCode::OK);
    let (second, second_body) = post(app, json_request("/api/register", body, None)).await;
    assert_eq!(second, StatusCode::CONFLICT);
    assert!(second_body["error"].is_string());
}

#[tokio::test]
async fn login_failures_are_unauthorized_without_enumeration() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let app = void_server::app::build_router(state_with(Some(pool.clone()), 100));
    let username = unique_username("login");
    post(
        app.clone(),
        json_request(
            "/api/register",
            json!({ "username": username, "password": "hunter2hunter2" }),
            None,
        ),
    )
    .await;

    let wrong_password = post(
        app.clone(),
        json_request(
            "/api/login",
            json!({ "username": username, "password": "wrong-password" }),
            None,
        ),
    )
    .await;
    assert_eq!(wrong_password.0, StatusCode::UNAUTHORIZED);

    let unknown_user = unique_username("nobody");
    let unknown = post(
        app,
        json_request(
            "/api/login",
            json!({ "username": unknown_user, "password": "hunter2hunter2" }),
            None,
        ),
    )
    .await;
    assert_eq!(unknown.0, StatusCode::UNAUTHORIZED);
    // Identical error text for both failure modes.
    assert_eq!(wrong_password.1["error"], unknown.1["error"]);
}

#[tokio::test]
async fn logout_invalidates_the_session() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let app = void_server::app::build_router(state_with(Some(pool.clone()), 30));
    let username = unique_username("out");
    let (_, body) = post(
        app.clone(),
        json_request(
            "/api/register",
            json!({ "username": username, "password": "hunter2hunter2" }),
            None,
        ),
    )
    .await;
    let token = body["token"].as_str().unwrap().to_string();
    assert!(auth::resolve_session(&pool, &token).await.is_some());

    let (status, _) = post(
        app.clone(),
        json_request("/api/logout", json!({}), Some(&token)),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        auth::resolve_session(&pool, &token).await.is_none(),
        "logged-out token must not resolve"
    );
}

#[tokio::test]
async fn rate_limiter_blocks_excess_attempts() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    // max_attempts=3: the first three calls pass the limiter, the fourth is 429.
    let app = void_server::app::build_router(state_with(Some(pool), 3));
    let username = unique_username("rl");
    let body = json!({ "username": username, "password": "hunter2hunter2" });
    for i in 0..3 {
        let (status, _) = post(
            app.clone(),
            json_request("/api/register", body.clone(), None),
        )
        .await;
        assert_ne!(
            status,
            StatusCode::TOO_MANY_REQUESTS,
            "attempt {i} should pass the limiter"
        );
    }
    let (status, _) = post(app, json_request("/api/register", body, None)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn sql_metacharacter_username_is_rejected_and_table_survives() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let app = void_server::app::build_router(state_with(Some(pool.clone()), 30));
    let (status, _) = post(
        app,
        json_request(
            "/api/register",
            json!({ "username": "evil'; DROP TABLE users;--", "password": "hunter2hunter2" }),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let count: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await
        .expect("users table must still exist");
    assert!(count.0 >= 0);
}

#[tokio::test]
async fn limiter_window_logic_under_injected_time() {
    // Pure-logic guard that the wired limiter actually uses its window.
    let limiter = RateLimiter::new(2, Duration::from_secs(600));
    let base = Instant::now();
    assert!(limiter.check("k", base));
    assert!(limiter.check("k", base));
    assert!(!limiter.check("k", base));
    let later = base.checked_add(Duration::from_secs(601)).unwrap();
    assert!(limiter.check("k", later));
}
