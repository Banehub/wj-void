use std::sync::Arc;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::Router;

use crate::auth;
use crate::ratelimit::RateLimiter;

#[derive(Clone)]
pub struct AppState {
    pub config: crate::config::Config,
    pub pool: Option<sqlx::MySqlPool>,
    pub limiter: Arc<RateLimiter>,
    pub registry: Arc<crate::ws::ConnRegistry>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/unread", get(unread))
        .route("/api/version", get(version))
        .route("/ws", get(crate::ws::ws_handler))
        .with_state(state)
}

/// Latest client release info, read tolerantly from disk: an absent or
/// malformed file yields nulls, never an error response.
async fn version(State(state): State<AppState>) -> Json<crate::version::ReleaseInfo> {
    let info = match tokio::fs::read_to_string(&state.config.release_info_path).await {
        Err(err) => {
            // Absent before the first deploy is normal.
            tracing::debug!("release info unreadable ({}); serving nulls", err);
            crate::version::ReleaseInfo::default()
        }
        Ok(raw) => match crate::version::parse_release_info(&raw) {
            Ok(info) => info,
            Err(reason) => {
                tracing::warn!(
                    "malformed release info at {}: {reason}; serving nulls",
                    state.config.release_info_path
                );
                crate::version::ReleaseInfo::default()
            }
        },
    };
    Json(info)
}

/// Per-channel unread counts for the bearer's memberships. A message counts
/// as unread when it was written by someone else and its id is newer than
/// the requester's last read marker in that channel.
async fn unread(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "missing bearer token" })),
        )
            .into_response();
    };
    let Some(pool) = &state.pool else {
        return no_database();
    };
    let Some(user) = auth::resolve_session(pool, &token).await else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "invalid or expired session" })),
        )
            .into_response();
    };

    #[derive(sqlx::FromRow)]
    struct CountRow {
        channel_id: i64,
        cnt: i64,
    }
    let rows: Result<Vec<CountRow>, sqlx::Error> = sqlx::query_as(
        "SELECT c.id AS channel_id, COUNT(m.id) AS cnt \
         FROM channels c \
         JOIN guild_memberships gm ON gm.guild_id = c.guild_id AND gm.user_id = ? \
         LEFT JOIN read_states rs ON rs.channel_id = c.id AND rs.user_id = ? \
         LEFT JOIN messages m ON m.channel_id = c.id \
             AND m.author_id != ? AND m.deleted = 0 \
             AND m.id > COALESCE(rs.last_read_message_id, 0) \
         GROUP BY c.id",
    )
    .bind(user.id)
    .bind(user.id)
    .bind(user.id)
    .fetch_all(pool)
    .await;

    match rows {
        Ok(rows) => {
            let map: serde_json::Map<String, serde_json::Value> = rows
                .into_iter()
                .map(|r| (r.channel_id.to_string(), serde_json::json!(r.cnt)))
                .collect();
            Json(serde_json::Value::Object(map)).into_response()
        }
        Err(err) => {
            tracing::error!("unread query failed: {err}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "internal error" })),
            )
                .into_response()
        }
    }
}

async fn healthz(State(state): State<AppState>) -> impl IntoResponse {
    let database = if state.pool.is_some() {
        "configured"
    } else {
        "absent"
    };
    (
        StatusCode::OK,
        Json(serde_json::json!({ "status": "ok", "database": database })),
    )
}

#[derive(serde::Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

fn too_many_requests() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(serde_json::json!({ "error": "too many attempts; try again later" })),
    )
        .into_response()
}

fn no_database() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(serde_json::json!({ "error": "database not configured" })),
    )
        .into_response()
}

/// Rate-limit key is the normalized username. Client IPs arrive via
/// `CF-Connecting-IP` behind Cloudflare and can be folded into the key later.
fn over_limit(state: &AppState, username: &str) -> bool {
    !state
        .limiter
        .check(&username.trim().to_ascii_lowercase(), std::time::Instant::now())
}

async fn register(
    State(state): State<AppState>,
    Json(creds): Json<Credentials>,
) -> Response {
    if over_limit(&state, &creds.username) {
        return too_many_requests();
    }
    let Some(pool) = &state.pool else {
        return no_database();
    };
    if let Err(err) = auth::create_user(pool, &creds.username, &creds.password).await {
        return err.into_response();
    }
    // Auto-login on successful registration.
    match auth::login(
        pool,
        &creds.username,
        &creds.password,
        state.config.session_ttl_days,
    )
    .await
    {
        Ok((token, user)) => (
            StatusCode::OK,
            Json(serde_json::json!({ "token": token, "user": user })),
        )
            .into_response(),
        Err(err) => err.into_response(),
    }
}

async fn login(State(state): State<AppState>, Json(creds): Json<Credentials>) -> Response {
    if over_limit(&state, &creds.username) {
        return too_many_requests();
    }
    let Some(pool) = &state.pool else {
        return no_database();
    };
    match auth::login(
        pool,
        &creds.username,
        &creds.password,
        state.config.session_ttl_days,
    )
    .await
    {
        Ok((token, user)) => (
            StatusCode::OK,
            Json(serde_json::json!({ "token": token, "user": user })),
        )
            .into_response(),
        Err(err) => err.into_response(),
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    // Auth check first: a request without credentials is unauthorized
    // regardless of database availability.
    let Some(token) = bearer_token(&headers) else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "missing bearer token" })),
        )
            .into_response();
    };
    let Some(pool) = &state.pool else {
        return no_database();
    };
    match auth::logout(pool, &token).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => err.into_response(),
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    value
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::time::Duration;
    use tower::ServiceExt;

    fn test_state() -> AppState {
        AppState {
            config: crate::config::Config::from_map(&HashMap::new()),
            pool: None,
            limiter: Arc::new(RateLimiter::new(30, Duration::from_secs(600))),
            registry: Arc::new(crate::ws::ConnRegistry::default()),
        }
    }

    #[tokio::test]
    async fn healthz_returns_ok() {
        let res = build_router(test_state())
            .oneshot(
                axum::http::Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("\"ok\""), "got {text}");
        assert!(text.contains("absent"), "got {text}");
    }

    #[tokio::test]
    async fn login_without_database_returns_503() {
        let res = build_router(test_state())
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/login")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(r#"{"username":"john","password":"hunter2hunter2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn logout_without_bearer_token_is_unauthorized() {
        let res = build_router(test_state())
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/logout")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
