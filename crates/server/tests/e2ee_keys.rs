//! Gated end-to-end tests for the E2EE server surface: key publication via
//! login/register, the membership-gated /api/members endpoint, and proof
//! that envelope-map content passes through the server untouched (and
//! round-trips between two real clients). Skips when VOID_TEST_DATABASE_URL
//! is unset.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use shared::{
    decrypt_own, encode_client, encrypt_for_members, parse_server, ClientMessage, IdentityKey,
    MemberKey, ServerMessage, UserPublic,
};
use tokio_tungstenite::tungstenite::Message;
use void_server::{app::AppState, config::Config, ratelimit::RateLimiter, ws::ConnRegistry};

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn maybe_pool() -> Option<sqlx::MySqlPool> {
    match std::env::var("VOID_TEST_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => {
            let pool = sqlx::mysql::MySqlPoolOptions::new()
                .max_connections(3)
                .connect(&url)
                .await
                .expect("connect to test database");
            sqlx::migrate!("./migrations")
                .run(&pool)
                .await
                .expect("migrations");
            Some(pool)
        }
        _ => {
            eprintln!("SKIP: VOID_TEST_DATABASE_URL unset");
            None
        }
    }
}

fn test_state(pool: Option<sqlx::MySqlPool>) -> AppState {
    let mut map = HashMap::new();
    if let Ok(url) = std::env::var("VOID_TEST_DATABASE_URL") {
        if !url.trim().is_empty() {
            map.insert("DATABASE_URL".to_string(), url);
        }
    }
    AppState {
        config: Config::from_map(&map),
        pool,
        limiter: Arc::new(RateLimiter::new(100, Duration::from_secs(600))),
        registry: Arc::new(ConnRegistry::default()),
    }
}

async fn spawn_server(pool: sqlx::MySqlPool) -> String {
    let app = void_server::app::build_router(test_state(Some(pool)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

/// Registers a user, optionally publishing an E2EE key with the session.
async fn register(base: &str, username: &str, public_key: Option<&str>) -> (String, i64) {
    let client = reqwest::Client::new();
    let mut body = json!({ "username": username, "password": "hunter2hunter2" });
    if let Some(key) = public_key {
        body["public_key"] = json!(key);
    }
    let res = client
        .post(format!("{base}/api/register"))
        .json(&body)
        .send()
        .await
        .expect("register request");
    let status = res.status();
    let value: Value = res.json().await.expect("json body");
    assert!(status.is_success(), "register failed ({status}): {value}");
    (
        value["token"].as_str().expect("token").to_string(),
        value["user"]["id"].as_i64().expect("user id"),
    )
}

async fn connect(base: &str, token: &str) -> WsStream {
    let url = format!("{}/ws?token={}", base.replace("http://", "ws://"), token);
    let (socket, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("websocket upgrade");
    socket
}

async fn recv_server(socket: &mut WsStream) -> ServerMessage {
    // The server's first heartbeat ping arrives immediately; skip control
    // frames while waiting for the next protocol message.
    for _ in 0..20 {
        if let Some(Ok(Message::Text(text))) =
            tokio::time::timeout(Duration::from_secs(5), socket.next())
                .await
                .expect("frame within 5s")
        {
            return parse_server(text.as_ref()).expect("parse frame").1;
        }
    }
    panic!("no text frame within 20 frames");
}

/// Connects a user and returns their socket plus first text channel id
/// (Ready carries the guild tree; connecting also triggers
/// ensure_default_guild).
async fn ready_channel(base: &str, token: &str) -> (WsStream, i64, UserPublic) {
    let mut socket = connect(base, token).await;
    match recv_server(&mut socket).await {
        ServerMessage::Ready { user, guilds } => {
            let channel = guilds
                .iter()
                .flat_map(|g| g.channels.iter())
                .find(|c| c.kind == "text")
                .map(|c| c.id)
                .expect("a text channel exists");
            (socket, channel, user)
        }
        other => panic!("expected Ready, got {other:?}"),
    }
}

async fn members(base: &str, token: &str, channel_id: i64) -> reqwest::StatusCode {
    // Helper for status-only assertions.
    let res = reqwest::Client::new()
        .get(format!("{base}/api/members?channel_id={channel_id}"))
        .bearer_auth(token)
        .send()
        .await
        .expect("members request");
    res.status()
}

async fn fetch_members(base: &str, token: &str, channel_id: i64) -> Vec<MemberKey> {
    let res = reqwest::Client::new()
        .get(format!("{base}/api/members?channel_id={channel_id}"))
        .bearer_auth(token)
        .send()
        .await
        .expect("members request");
    assert!(
        res.status().is_success(),
        "members failed: {:?}",
        res.status()
    );
    let body: Value = res.json().await.expect("json body");
    serde_json::from_value::<Vec<MemberKey>>(body).expect("member list shape")
}

fn unique(prefix: &str) -> String {
    // Usernames allow only a-z, 0-9, underscore, dot — no hyphens anywhere,
    // so sanitize both the caller's prefix and the random suffix.
    let safe_prefix = prefix.replace('-', "_");
    format!(
        "{safe_prefix}_{}",
        &uuid::Uuid::new_v4().to_string().replace('-', "")[..8]
    )
}

#[tokio::test]
async fn register_publishes_key_and_members_serves_it() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool).await;
    let alice = IdentityKey::generate();
    let (token, id) = register(&base, &unique("alice"), Some(&alice.public_key)).await;
    // Connecting triggers guild creation; Ready yields the first text channel.
    let (_, channel_id, user) = ready_channel(&base, &token).await;
    assert_eq!(user.id, id);

    let list = fetch_members(&base, &token, channel_id).await;
    let mine = list
        .iter()
        .find(|m| m.user_id == id)
        .expect("self in members");
    assert_eq!(mine.public_key.as_deref(), Some(alice.public_key.as_str()));
}

#[tokio::test]
async fn login_republishes_key() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool).await;
    let bob_name = unique("bob");
    // Register without a key, then publish one via a later login.
    let (token_a, _) = register(&base, &unique("alice-a"), None).await;
    let (token_b, _) = register(&base, &bob_name, None).await;
    // Bob must connect to join the Welcome guild — /api/members only lists
    // actual guild members. Keep his socket alive for the test duration.
    let _sock_b = ready_channel(&base, &token_b).await.0;
    let (_, channel_id, _) = ready_channel(&base, &token_a).await;

    // The Welcome guild is shared across test runs, so scope the assertion
    // to this run's own users rather than the whole member list.
    let before = fetch_members(&base, &token_a, channel_id).await;
    let bob_before = before.iter().find(|m| m.username == bob_name);
    assert!(
        bob_before.map(|m| m.public_key.is_none()).unwrap_or(false),
        "bob must have no key before login: {before:?}"
    );

    let carol = IdentityKey::generate();
    let res = reqwest::Client::new()
        .post(format!("{base}/api/login"))
        .json(&json!({
            "username": bob_name,
            "password": "hunter2hunter2",
            "public_key": carol.public_key,
        }))
        .send()
        .await
        .expect("login request");
    assert!(
        res.status().is_success(),
        "login failed: {:?}",
        res.status()
    );

    let after = fetch_members(&base, &token_a, channel_id).await;
    assert_eq!(
        after
            .iter()
            .find(|m| m.username == bob_name)
            .and_then(|m| m.public_key.as_deref()),
        Some(carol.public_key.as_str()),
        "bob's key must be visible after login: {after:?}"
    );
}

#[tokio::test]
async fn malformed_public_key_is_rejected() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool).await;
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let short_key = B64.encode([7u8; 16]); // wrong length
    let client = reqwest::Client::new();
    let res = client
        .post(format!("{base}/api/register"))
        .json(&json!({
            "username": unique("bad-key"),
            "password": "hunter2hunter2",
            "public_key": short_key,
        }))
        .send()
        .await
        .expect("register request");
    assert_eq!(res.status(), reqwest::StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn members_endpoint_is_gated() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool).await;
    let (token, _) = register(&base, &unique("erin"), None).await;
    let (_, channel_id, _) = ready_channel(&base, &token).await;

    // No bearer → 401.
    assert_eq!(
        members(&base, "", channel_id).await,
        reqwest::StatusCode::UNAUTHORIZED
    );
    // Valid session, channel the requester is not in → 403.
    assert_eq!(
        members(&base, &token, 999_999).await,
        reqwest::StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn envelope_content_round_trips_between_two_clients() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool).await;

    let alice = IdentityKey::generate();
    let bob = IdentityKey::generate();
    let (token_a, id_a) = register(&base, &unique("alice-e2e"), Some(&alice.public_key)).await;
    let (token_b, id_b) = register(&base, &unique("bob-e2e"), Some(&bob.public_key)).await;

    let (mut sock_a, channel_id, _) = ready_channel(&base, &token_a).await;
    let (mut sock_b, _, _) = ready_channel(&base, &token_b).await;
    // Both land in the same shared Welcome guild; publish keys for each other.
    let members_list = fetch_members(&base, &token_a, channel_id).await;
    let recipients: Vec<(i64, Option<String>)> = members_list
        .iter()
        .map(|m| (m.user_id, m.public_key.clone()))
        .collect();

    // Alice seals "hello void" to every member, exactly as the client does.
    let plaintext = "hello void";
    let encrypted = encrypt_for_members(plaintext, &recipients, id_a, &alice.public_key).unwrap();
    assert!(
        !encrypted.contains(plaintext),
        "content must not be cleartext"
    );

    let client_msg_id = uuid::Uuid::new_v4().to_string();
    sock_a
        .send(Message::Text(
            encode_client(&ClientMessage::SendMessage {
                channel_id,
                content: encrypted.clone(),
                client_msg_id: client_msg_id.clone(),
            })
            .into(),
        ))
        .await
        .expect("send");

    // Bob receives the identical opaque envelope and unseals it himself.
    // recv_server already skips control frames, so one read suffices.
    let received = match recv_server(&mut sock_b).await {
        ServerMessage::Message {
            content, author, ..
        } if author.id == id_a => content,
        other => panic!("expected a message from alice, got {other:?}"),
    };
    assert_eq!(received, encrypted, "server must relay content verbatim");
    assert_eq!(
        decrypt_own(&received, id_b, &bob.secret_key).as_deref(),
        Some(plaintext),
        "bob decrypts what alice sealed to him"
    );
}
