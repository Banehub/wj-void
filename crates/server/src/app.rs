use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json};
use axum::routing::get;
use axum::Router;

#[derive(Clone)]
pub struct AppState {
    // Read by the auth/rate-limit handlers added in later foundation tasks.
    #[allow(dead_code)]
    pub config: crate::config::Config,
    pub pool: Option<sqlx::MySqlPool>,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .with_state(state)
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use std::collections::HashMap;
    use tower::ServiceExt;

    fn test_state() -> AppState {
        AppState {
            config: crate::config::Config::from_map(&HashMap::new()),
            pool: None,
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
}
