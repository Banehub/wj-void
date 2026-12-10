//! Network bridge: performs the `Effect`s the pure state machine asks for
//! (HTTP auth, unread fetches, WebSocket send/receive) and feeds results
//! back as `Msg`s. The WebSocket reconnects automatically with exponential
//! backoff capped at 30 s.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use shared::{
    decrypt_own, encode_client, encrypt_for_members, parse_server, ClientMessage, IdentityKey,
    MemberKey, ServerMessage, UserPublic,
};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::app::{Effect, Msg};
use crate::keystore;

/// Longest gap between reconnect attempts.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Session state shared between the effect loop and the WS task: who we are
/// (to unseal incoming messages) and cached channel member keys (to seal
/// outgoing ones).
#[derive(Default)]
struct NetState {
    user_id: Option<i64>,
    member_keys: HashMap<i64, Vec<(i64, Option<String>)>>,
}

type SharedNetState = Arc<Mutex<NetState>>;

fn net_state(state: &SharedNetState) -> std::sync::MutexGuard<'_, NetState> {
    // A panic in another holder must not brick networking; recover the data.
    state.lock().unwrap_or_else(|e| e.into_inner())
}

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
    // Device identity for E2EE: generated on first run, then persisted. An
    // unusable keystore falls back to an ephemeral key — the app keeps
    // working, but past ciphertexts stay unreadable after a restart.
    let identity = keystore::load_or_create().unwrap_or_else(|err| {
        tracing::error!("identity keystore unavailable ({err}); using ephemeral key");
        IdentityKey::generate()
    });
    let state: SharedNetState = Arc::new(Mutex::new(NetState::default()));

    while let Some(effect) = effect_rx.recv().await {
        match effect {
            Effect::HttpLogin { username, password } => {
                let creds = AuthCreds {
                    username: &username,
                    password: &password,
                    public_key: &identity.public_key,
                };
                auth_call(
                    client.clone(),
                    &base_url,
                    "/api/login",
                    &creds,
                    &state,
                    msg_tx.clone(),
                )
                .await;
            }
            Effect::HttpRegister { username, password } => {
                let creds = AuthCreds {
                    username: &username,
                    password: &password,
                    public_key: &identity.public_key,
                };
                auth_call(
                    client.clone(),
                    &base_url,
                    "/api/register",
                    &creds,
                    &state,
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
                    identity.clone(),
                    state.clone(),
                )));
            }
            Effect::WsSend(msg) => match msg {
                ClientMessage::SendMessage {
                    channel_id,
                    content,
                    client_msg_id,
                } => {
                    // Seal to every member's published key before handing
                    // the envelope map to the WS task. Never falls back to
                    // plaintext: without a session or keys we surface an
                    // error instead of leaking content.
                    let members = ensure_members(
                        &client,
                        &base_url,
                        current_token.as_deref(),
                        &state,
                        channel_id,
                    )
                    .await;
                    let self_id = net_state(&state).user_id;
                    match self_id {
                        Some(uid) => {
                            match encrypt_for_members(&content, &members, uid, &identity.public_key)
                            {
                                Ok(encrypted) => {
                                    let _ = out_tx.send(ClientMessage::SendMessage {
                                        channel_id,
                                        content: encrypted,
                                        client_msg_id,
                                    });
                                }
                                Err(err) => {
                                    tracing::warn!("message encryption failed: {err}");
                                    let _ = msg_tx
                                        .send(Msg::WsGone("could not encrypt this message".into()));
                                }
                            }
                        }
                        None => {
                            let _ =
                                msg_tx.send(Msg::WsGone("sign in before sending messages".into()));
                        }
                    }
                }
                other => {
                    // Dropped silently when no WS task is subscribed yet.
                    let _ = out_tx.send(other);
                }
            },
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

/// Fetches (and caches) a channel's member list with published E2EE public
/// keys. Returns an empty vec on any failure — callers must not read that
/// as "no members", only as "not ready to seal yet".
async fn ensure_members(
    client: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    state: &SharedNetState,
    channel_id: i64,
) -> Vec<(i64, Option<String>)> {
    if let Some(cached) = net_state(state).member_keys.get(&channel_id) {
        return cached.clone();
    }
    let Some(token) = token else {
        return Vec::new();
    };
    let res = client
        .get(format!("{base}/api/members?channel_id={channel_id}"))
        .bearer_auth(token)
        .send()
        .await;
    let members = match res {
        Ok(res) if res.status().is_success() => {
            let body: Value = res.json().await.unwrap_or(Value::Null);
            let mut out = Vec::new();
            if let Some(arr) = body.as_array() {
                for item in arr {
                    if let Ok(key) = serde_json::from_value::<MemberKey>(item.clone()) {
                        out.push((key.user_id, key.public_key));
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    };
    if !members.is_empty() {
        // Only cache successes; a failure retries on the next send.
        net_state(state)
            .member_keys
            .insert(channel_id, members.clone());
    }
    members
}

/// Credentials for register/login, including this device's published E2EE key.
struct AuthCreds<'a> {
    username: &'a str,
    password: &'a str,
    /// Optional server-side; old servers simply ignore the field.
    public_key: &'a str,
}

async fn auth_call(
    client: reqwest::Client,
    base: &str,
    path: &str,
    creds: &AuthCreds<'_>,
    state: &SharedNetState,
    msg_tx: mpsc::UnboundedSender<Msg>,
) {
    let result = match client
        .post(format!("{base}{path}"))
        .json(&serde_json::json!({
            "username": creds.username,
            "password": creds.password,
            // Publishes this device's E2EE key with the session (E2EE v1).
            "public_key": creds.public_key,
        }))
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
                    _ => body["error"].as_str().unwrap_or("server error").to_string(),
                })
            }
        }
    };
    let msg = match result {
        Ok((token, user)) => {
            net_state(state).user_id = Some(user.id);
            Msg::LoggedIn { token, user }
        }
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
    identity: IdentityKey,
    state: SharedNetState,
) {
    let ws_url = format!(
        "{}/ws?token={}",
        base.replace("http://", "ws://")
            .replace("https://", "wss://"),
        token
    );
    let mut backoff = Duration::from_secs(1);

    loop {
        let connected = match tokio_tungstenite::connect_async(&ws_url).await {
            Ok((mut socket, _)) => {
                // Fresh counts right after (re)connecting.
                fetch_unread(client.clone(), &base, &token, msg_tx.clone()).await;
                pump(&mut socket, &mut outbound, &msg_tx, &identity, &state).await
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
    identity: &IdentityKey,
    state: &SharedNetState,
) -> bool {
    loop {
        tokio::select! {
            incoming = socket.next() => match incoming {
                Some(Ok(WsMessage::Text(text))) => {
                    if let Ok((_, server_msg)) = parse_server(text.as_ref()) {
                        // Ready carries the guild/channel tree; messages are
                        // unsealed here so the pure state machine only ever
                        // sees plaintext.
                        match server_msg {
                            ServerMessage::Ready { user, guilds } => {
                                let _ = msg_tx.send(Msg::Ready(user, guilds));
                            }
                            ServerMessage::Message {
                                id,
                                channel_id,
                                author,
                                content,
                                created_at,
                                client_msg_id,
                            } => {
                                let self_id = net_state(state).user_id;
                                // Fall back to the raw string when this is
                                // not an envelope for us (legacy plaintext,
                                // undecryptable history, …).
                                let content = match self_id {
                                    Some(uid) => decrypt_own(&content, uid, &identity.secret_key)
                                        .unwrap_or(content),
                                    None => content,
                                };
                                let _ = msg_tx.send(Msg::Incoming(ServerMessage::Message {
                                    id,
                                    channel_id,
                                    author,
                                    content,
                                    created_at,
                                    client_msg_id,
                                }));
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
