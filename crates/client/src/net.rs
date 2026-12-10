//! Network bridge: performs the `Effect`s the pure state machine asks for
//! (HTTP auth, unread fetches, WebSocket send/receive) and feeds results
//! back as `Msg`s. The WebSocket reconnects automatically with exponential
//! backoff capped at 30 s.

use std::collections::HashMap;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use shared::{encode_client, parse_server, ClientMessage, ServerMessage, UserPublic};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::app::{Effect, Msg};

/// Longest gap between reconnect attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

pub async fn run(
    mut effect_rx: mpsc::UnboundedReceiver<Effect>,
    msg_tx: mpsc::UnboundedSender<Msg>,
    base_url: String,
) {
    let client = reqwest::Client::new();
    // Outbound protocol messages survive reconnects: the WS task subscribes
    // fresh on every connection, senders just push.
    let (out_tx, _) = broadcast::channel::<ClientMessage>(256);
    let mut ws_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut current_token: Option<String> = None;

    while let Some(effect) = effect_rx.recv().await {
        match effect {
            Effect::HttpLogin { username, password } => {
                auth_call(
                    client.clone(),
                    &base_url,
                    "/api/login",
                    &username,
                    &password,
                    msg_tx.clone(),
                )
                .await;
            }
            Effect::HttpRegister { username, password } => {
                auth_call(
                    client.clone(),
                    &base_url,
                    "/api/register",
                    &username,
                    &password,
                    msg_tx.clone(),
                )
                .await;
            }
            Effect::WsConnect { token } => {
                if let Some(handle) = ws_task.take() {
                    handle.abort();
                }
                current_token = Some(token.clone());
                ws_task = Some(tokio::spawn(ws_session(
                    token,
                    base_url.clone(),
                    client.clone(),
                    msg_tx.clone(),
                    out_tx.subscribe(),
                )));
            }
            Effect::WsSend(msg) => {
                // Dropped silently when no WS task is subscribed yet.
                let _ = out_tx.send(msg);
            }
            Effect::HttpUnread => {
                if let Some(token) = current_token.clone() {
                    fetch_unread(client.clone(), &base_url, &token, msg_tx.clone()).await;
                }
            }
            // Handled by the GUI runtime (opens the OS browser); nothing to
            // do on the net side.
            Effect::OpenUrl(_) => {}
        }
    }
}

async fn auth_call(
    client: reqwest::Client,
    base: &str,
    path: &str,
    username: &str,
    password: &str,
    msg_tx: mpsc::UnboundedSender<Msg>,
) {
    let result = match client
        .post(format!("{base}{path}"))
        .json(&serde_json::json!({ "username": username, "password": password }))
        .send()
        .await
    {
        Err(err) => Err(format!("cannot reach server ({err})")),
        Ok(res) => {
            let status = res.status();
            let body: Value = res.json().await.unwrap_or(Value::Null);
            if status.is_success() {
                let token = body["token"]
                    .as_str()
                    .ok_or("server response missing token")
                    .map(str::to_string);
                let user: Result<UserPublic, _> = serde_json::from_value(body["user"].clone());
                match (token, user) {
                    (Ok(token), Ok(user)) => Ok((token, user)),
                    _ => Err("server response was malformed".into()),
                }
            } else {
                Err(match status.as_u16() {
                    401 => body["error"]
                        .as_str()
                        .unwrap_or("invalid username or password")
                        .to_string(),
                    429 => "too many attempts — wait a moment".to_string(),
                    _ => body["error"]
                        .as_str()
                        .unwrap_or("server error")
                        .to_string(),
                })
            }
        }
    };
    let msg = match result {
        Ok((token, user)) => Msg::LoggedIn { token, user },
        Err(reason) => Msg::LoginFailed(reason),
    };
    let _ = msg_tx.send(msg);
}

async fn fetch_unread(
    client: reqwest::Client,
    base: &str,
    token: &str,
    msg_tx: mpsc::UnboundedSender<Msg>,
) {
    let res = client
        .get(format!("{base}/api/unread"))
        .bearer_auth(token)
        .send()
        .await;
    let counts = match res {
        Ok(res) if res.status().is_success() => {
            let body: Value = res.json().await.unwrap_or(Value::Null);
            let mut map = HashMap::new();
            if let Some(obj) = body.as_object() {
                for (key, value) in obj {
                    if let (Ok(channel), Some(count)) = (key.parse::<i64>(), value.as_u64()) {
                        map.insert(channel, count as u32);
                    }
                }
            }
            map
        }
        _ => return, // unread badges are best-effort
    };
    let _ = msg_tx.send(Msg::UnreadCounts(counts));
}

/// One WebSocket session with automatic reconnect. Runs until the task is
/// aborted (a new WsConnect replaces it).
async fn ws_session(
    token: String,
    base: String,
    client: reqwest::Client,
    msg_tx: mpsc::UnboundedSender<Msg>,
    mut outbound: broadcast::Receiver<ClientMessage>,
) {
    let ws_url = format!(
        "{}/ws?token={}",
        base.replace("http://", "ws://").replace("https://", "wss://"),
        token
    );
    let mut backoff = Duration::from_secs(1);

    loop {
        let connected = match tokio_tungstenite::connect_async(&ws_url).await {
            Ok((mut socket, _)) => {
                // Fresh counts right after (re)connecting.
                fetch_unread(client.clone(), &base, &token, msg_tx.clone()).await;
                pump(&mut socket, &mut outbound, &msg_tx).await
            }
            Err(_) => false,
        };
        if connected {
            backoff = Duration::from_secs(1);
        }
        let _ = msg_tx.send(Msg::WsGone(format!(
            "connection lost — reconnecting in {}s",
            backoff.as_secs()
        )));
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// Drives one live connection. Returns true when the session ended without
/// a local error (so backoff can reset), false on transport failure.
async fn pump(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    outbound: &mut broadcast::Receiver<ClientMessage>,
    msg_tx: &mpsc::UnboundedSender<Msg>,
) -> bool {
    loop {
        tokio::select! {
            incoming = socket.next() => match incoming {
                Some(Ok(WsMessage::Text(text))) => {
                    if let Ok((_, server_msg)) = parse_server(text.as_ref()) {
                        // Ready carries the guild/channel tree; everything
                        // else flows through as a plain incoming message.
                        match server_msg {
                            ServerMessage::Ready { user, guilds } => {
                                let _ = msg_tx.send(Msg::Ready(user, guilds));
                            }
                            other => {
                                let _ = msg_tx.send(Msg::Incoming(other));
                            }
                        }
                    }
                }
                Some(Ok(WsMessage::Ping(payload))) => {
                    if socket.send(WsMessage::Pong(payload)).await.is_err() {
                        return false;
                    }
                }
                Some(Ok(WsMessage::Close(_))) | None => return true,
                Some(Err(_)) => return false,
                _ => {}
            },
            outbound = outbound.recv() => match outbound {
                Ok(msg) => {
                    if socket
                        .send(WsMessage::Text(encode_client(&msg).into()))
                        .await
                        .is_err()
                    {
                        return false;
                    }
                }
                // Lagged behind or sender gone: reconnect to resync.
                Err(_) => return false,
            },
        }
    }
}
