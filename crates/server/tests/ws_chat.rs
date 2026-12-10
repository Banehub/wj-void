//! Gated end-to-end WebSocket chat tests against a real MySQL and a live
//! in-process server. Skips cleanly when VOID_TEST_DATABASE_URL is unset.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use shared::{encode_client, parse_server, ClientMessage, ServerMessage};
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

fn test_state(pool: Option<sqlx::MySqlPool>, heartbeat_secs: u64) -> AppState {
    let mut map = HashMap::new();
    if let Ok(url) = std::env::var("VOID_TEST_DATABASE_URL") {
        if !url.trim().is_empty() {
            map.insert("DATABASE_URL".to_string(), url);
        }
    }
    if heartbeat_secs > 0 {
        map.insert(
            "VOID_HEARTBEAT_SECS".to_string(),
            heartbeat_secs.to_string(),
        );
    }
    AppState {
        config: Config::from_map(&map),
        pool,
        limiter: Arc::new(RateLimiter::new(100, Duration::from_secs(600))),
        registry: Arc::new(ConnRegistry::default()),
    }
}

/// Boots the full router on an ephemeral port and returns its base URL.
async fn spawn_server(pool: sqlx::MySqlPool, heartbeat_secs: u64) -> String {
    let app = void_server::app::build_router(test_state(Some(pool), heartbeat_secs));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{addr}")
}

async fn register(base: &str, username: &str) -> (String, i64) {
    let client = reqwest::Client::new();
    let res = client
        .post(format!("{base}/api/register"))
        .json(&json!({ "username": username, "password": "hunter2hunter2" }))
        .send()
        .await
        .expect("register request");
    assert!(
        res.status().is_success(),
        "register failed: {:?}",
        res.status()
    );
    let body: Value = res.json().await.expect("json body");
    (
        body["token"].as_str().expect("token").to_string(),
        body["user"]["id"].as_i64().expect("user id"),
    )
}

async fn connect(base: &str, token: &str) -> WsStream {
    let url = format!("{}/ws?token={}", base.replace("http://", "ws://"), token);
    let (socket, _) = tokio_tungstenite::connect_async(&url)
        .await
        .expect("websocket upgrade");
    socket
}

async fn next_frame(socket: &mut WsStream) -> Option<Message> {
    match tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("frame within 5s")
    {
        Some(Ok(msg)) => Some(msg),
        Some(Err(_)) | None => None,
    }
}

async fn recv_server(socket: &mut WsStream) -> ServerMessage {
    // Control frames (the server's first heartbeat ping arrives immediately)
    // are skipped while waiting for the next protocol message.
    for _ in 0..20 {
        if let Some(Message::Text(text)) = next_frame(socket).await {
            return parse_server(text.as_ref()).expect("parse frame").1;
        }
    }
    panic!("no text frame within 20 frames");
}

async fn send_client(socket: &mut WsStream, msg: &ClientMessage) {
    socket
        .send(Message::Text(encode_client(msg).into()))
        .await
        .expect("send frame");
}

/// First text channel id from a Ready message.
fn first_text_channel(ready: &ServerMessage) -> i64 {
    match ready {
        ServerMessage::Ready { guilds, .. } => guilds
            .iter()
            .flat_map(|g| g.channels.iter())
            .find(|c| c.kind == "text")
            .map(|c| c.id)
            .expect("a text channel in the default guild"),
        other => panic!("expected Ready, got {other:?}"),
    }
}

fn unique_username(prefix: &str) -> String {
    format!("{prefix}{}", &uuid::Uuid::new_v4().to_string()[..8])
}

#[tokio::test]
async fn chat_round_trip_persists_and_acks() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool.clone(), 0).await;
    let (token_a, _) = register(&base, &unique_username("wsa")).await;
    let (token_b, _) = register(&base, &unique_username("wsb")).await;

    let mut a = connect(&base, &token_a).await;
    let mut b = connect(&base, &token_b).await;
    let ready_a = recv_server(&mut a).await;
    let ready_b = recv_server(&mut b).await;
    assert!(matches!(ready_a, ServerMessage::Ready { .. }));
    assert!(matches!(ready_b, ServerMessage::Ready { .. }));
    let channel = first_text_channel(&ready_a);

    let client_msg_id = uuid::Uuid::new_v4().to_string();
    send_client(
        &mut a,
        &ClientMessage::SendMessage {
            channel_id: channel,
            content: "hello e2e".into(),
            client_msg_id: client_msg_id.clone(),
        },
    )
    .await;

    // B receives the message; A gets its own echo plus an ack.
    let received = recv_server(&mut b).await;
    match &received {
        ServerMessage::Message {
            id,
            channel_id,
            author,
            content,
            ..
        } => {
            assert!(*id > 0, "message must have a server id");
            assert_eq!(*channel_id, channel);
            assert_eq!(content, "hello e2e");
            assert_eq!(author.username, ready_a_user(&ready_a).username);
        }
        other => panic!("expected Message, got {other:?}"),
    }
    let mut acked = false;
    for _ in 0..3 {
        if let ServerMessage::MessageAck { client_msg_id: got } = recv_server(&mut a).await {
            assert_eq!(got, client_msg_id);
            acked = true;
            break;
        }
    }
    assert!(acked, "sender must receive MessageAck");

    // Idempotent retry: same (channel, client_msg_id) never inserts twice.
    send_client(
        &mut a,
        &ClientMessage::SendMessage {
            channel_id: channel,
            content: "hello e2e".into(),
            client_msg_id: client_msg_id.clone(),
        },
    )
    .await;
    let count: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM messages WHERE channel_id = ? AND client_msg_id = ?")
            .bind(channel)
            .bind(&client_msg_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count.0, 1, "duplicate client_msg_id must not insert again");
}

fn ready_a_user(ready: &ServerMessage) -> shared::UserPublic {
    match ready {
        ServerMessage::Ready { user, .. } => user.clone(),
        other => panic!("expected Ready, got {other:?}"),
    }
}

#[tokio::test]
async fn unread_endpoint_tracks_read_state() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool, 0).await;
    let (token_a, _) = register(&base, &unique_username("ura")).await;
    let (token_b, _) = register(&base, &unique_username("urb")).await;

    let mut a = connect(&base, &token_a).await;
    let mut b = connect(&base, &token_b).await;
    let ready_a = recv_server(&mut a).await;
    recv_server(&mut b).await;
    let channel = first_text_channel(&ready_a);

    send_client(
        &mut a,
        &ClientMessage::SendMessage {
            channel_id: channel,
            content: "unread-check".into(),
            client_msg_id: uuid::Uuid::new_v4().to_string(),
        },
    )
    .await;
    let msg = match recv_server(&mut b).await {
        ServerMessage::Message { id, .. } => id,
        other => panic!("expected Message, got {other:?}"),
    };

    let client = reqwest::Client::new();
    let unread: Value = client
        .get(format!("{base}/api/unread"))
        .bearer_auth(&token_b)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        unread[channel.to_string()].as_i64().unwrap_or(0) >= 1,
        "B should see unread messages in channel {channel}, got {unread}"
    );

    send_client(
        &mut b,
        &ClientMessage::Read {
            channel_id: channel,
            last_read_message_id: msg,
        },
    )
    .await;
    // Give the server a moment to persist the read state.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let unread_after: Value = client
        .get(format!("{base}/api/unread"))
        .bearer_auth(&token_b)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        unread_after[channel.to_string()].as_i64().unwrap_or(0),
        0,
        "reading up to the message must clear the unread count, got {unread_after}"
    );
}

#[tokio::test]
async fn garbage_frame_closes_only_that_connection() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool, 0).await;
    let (token_a, _) = register(&base, &unique_username("ga")).await;
    let (token_g, _) = register(&base, &unique_username("gg")).await;

    let mut a = connect(&base, &token_a).await;
    recv_server(&mut a).await; // Ready

    let mut g = connect(&base, &token_g).await;
    recv_server(&mut g).await; // Ready
    g.send(Message::Text("this is not json".into()))
        .await
        .unwrap();
    // The garbage connection gets an error and then closes.
    let err = recv_server(&mut g).await;
    match &err {
        ServerMessage::Error { code, .. } => assert_eq!(code, "BAD_MESSAGE"),
        other => panic!("expected Error, got {other:?}"),
    }
    // A stays alive: protocol ping still answered.
    send_client(&mut a, &ClientMessage::Ping).await;
    assert!(matches!(recv_server(&mut a).await, ServerMessage::Pong));
}

#[tokio::test]
async fn oversized_frame_is_rejected_without_killing_others() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool, 0).await;
    let (token_a, _) = register(&base, &unique_username("oa")).await;
    let (token_b, _) = register(&base, &unique_username("ob")).await;

    let mut a = connect(&base, &token_a).await;
    recv_server(&mut a).await;
    let mut b = connect(&base, &token_b).await;
    recv_server(&mut b).await;

    // 70 KiB frame exceeds the 64 KiB cap; server must close just that socket.
    let huge = "x".repeat(70 * 1024);
    b.send(Message::Text(huge.into())).await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match next_frame(&mut b).await {
                None | Some(Message::Close(_)) => return,
                _ => continue,
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "oversized frame must close the connection");

    // A is unaffected.
    send_client(&mut a, &ClientMessage::Ping).await;
    assert!(matches!(recv_server(&mut a).await, ServerMessage::Pong));
}

#[tokio::test]
async fn version_mismatch_gets_protocol_version_error() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    let base = spawn_server(pool, 0).await;
    let (token, _) = register(&base, &unique_username("va")).await;
    let mut c = connect(&base, &token).await;
    recv_server(&mut c).await;

    c.send(Message::Text(r#"{"v":999,"type":"ping"}"#.into()))
        .await
        .unwrap();
    match recv_server(&mut c).await {
        ServerMessage::Error { code, .. } => assert_eq!(code, "PROTOCOL_VERSION"),
        other => panic!("expected PROTOCOL_VERSION error, got {other:?}"),
    }
}

#[tokio::test]
async fn server_pings_and_stays_alive_when_answered() {
    let Some(pool) = maybe_pool().await else {
        return;
    };
    // Heartbeat of 1s so the whole test runs in a few seconds.
    let base = spawn_server(pool, 1).await;
    let (token, _) = register(&base, &unique_username("hb")).await;
    let mut c = connect(&base, &token).await;
    recv_server(&mut c).await; // Ready

    let mut pings = 0;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while pings < 2 && tokio::time::Instant::now() < deadline {
        match next_frame(&mut c).await {
            Some(Message::Ping(_)) => {
                pings += 1;
                // Keep last-in fresh so the silence timeout never fires.
                send_client(&mut c, &ClientMessage::Ping).await;
            }
            Some(Message::Text(text)) => {
                if let Ok((_, ServerMessage::Pong)) = parse_server(text.as_ref()) {
                    // protocol-level pong, fine
                }
            }
            Some(Message::Close(_)) | None => panic!("connection closed early"),
            _ => {}
        }
    }
    assert_eq!(pings, 2, "server must ping on the configured interval");
}
