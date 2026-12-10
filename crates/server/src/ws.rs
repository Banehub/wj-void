use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use shared::{encode_server, parse_client, ClientMessage, ServerMessage, UserPublic};
use tokio::sync::mpsc;

use crate::app::AppState;
use crate::auth;

#[derive(serde::Deserialize)]
pub struct WsQuery {
    pub token: String,
}

/// One live client connection. The writer side of a socket is reachable
/// through `tx`; fan-out is a matter of pushing encoded messages in.
struct Connection {
    id: u64,
    tx: mpsc::UnboundedSender<ServerMessage>,
}

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Default)]
pub struct ConnRegistry(Mutex<HashMap<i64, Vec<Connection>>>);

impl ConnRegistry {
    fn lock(&self) -> MutexGuard<'_, HashMap<i64, Vec<Connection>>> {
        // Recover from a poisoned lock rather than dropping fan-out.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, user_id: i64, tx: mpsc::UnboundedSender<ServerMessage>) -> u64 {
        let id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
        let mut map = self.lock();
        map.entry(user_id).or_default().push(Connection { id, tx });
        id
    }

    pub fn unregister(&self, user_id: i64, conn_id: u64) {
        let mut map = self.lock();
        if let Some(conns) = map.get_mut(&user_id) {
            conns.retain(|c| c.id != conn_id);
            if conns.is_empty() {
                map.remove(&user_id);
            }
        }
    }

    pub fn send_to(&self, user_id: i64, msg: ServerMessage) {
        let map = self.lock();
        if let Some(conns) = map.get(&user_id) {
            for conn in conns {
                let _ = conn.tx.send(msg.clone());
            }
        }
    }

    pub fn broadcast_to_users(&self, user_ids: &[i64], msg: ServerMessage) {
        for user_id in user_ids {
            self.send_to(*user_id, msg.clone());
        }
    }
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
) -> Response {
    let Some(pool) = &state.pool else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({ "error": "database not configured" })),
        )
            .into_response();
    };
    match auth::resolve_session(pool, &query.token).await {
        None => (StatusCode::UNAUTHORIZED, "invalid or expired session").into_response(),
        Some(user) => ws
            .max_message_size(64 * 1024)
            .on_upgrade(move |socket| handle_socket(socket, state, user)),
    }
}

async fn handle_socket(mut socket: WebSocket, state: AppState, user: UserPublic) {
    let Some(pool) = &state.pool else {
        return;
    };
    let heartbeat = Duration::from_secs(state.config.heartbeat_secs);

    let guilds = match auth::ensure_default_guild(pool, user.id).await {
        Ok(guilds) => guilds,
        Err(err) => {
            tracing::error!("ensure_default_guild failed for user {}: {err:?}", user.id);
            let encoded = encode_server(&ServerMessage::Error {
                code: "INTERNAL".into(),
                message: "could not load your servers".into(),
            });
            let _ = socket.send(Message::Text(encoded.into())).await;
            return;
        }
    };
    if socket
        .send(Message::Text(
            encode_server(&ServerMessage::Ready {
                user: user.clone(),
                guilds,
            })
            .into(),
        ))
        .await
        .is_err()
    {
        return;
    }

    let (tx, mut rx) = mpsc::unbounded_channel::<ServerMessage>();
    let conn_id = state.registry.register(user.id, tx);
    let mut interval = tokio::time::interval(heartbeat);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_in = Instant::now();

    loop {
        tokio::select! {
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        last_in = Instant::now();
                        if !handle_client_message(&mut socket, &state, &user, text.as_ref()).await {
                            break;
                        }
                    }
                    Some(Ok(Message::Binary(bytes))) => {
                        last_in = Instant::now();
                        let _ = bytes; // binary frames are not part of the protocol
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        last_in = Instant::now();
                        let _ = socket.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Pong(_))) => { last_in = Instant::now(); }
                    Some(Err(_)) => break,
                }
            }
            maybe_out = rx.recv() => {
                match maybe_out {
                    Some(msg) => {
                        if socket
                            .send(Message::Text(encode_server(&msg).into()))
                            .await
                            .is_err()
                        {
                            break;
                        }
                    }
                    None => break, // every sender dropped
                }
            }
            _ = interval.tick() => {
                if socket.send(Message::Ping(vec![].into())).await.is_err() {
                    break;
                }
                if last_in.elapsed() >= heartbeat * 3 {
                    break;
                }
            }
        }
    }

    state.registry.unregister(user.id, conn_id);
}

/// Handles one inbound text frame. Returns false when the connection must close.
async fn handle_client_message(
    socket: &mut WebSocket,
    state: &AppState,
    user: &UserPublic,
    raw: &str,
) -> bool {
    let parsed = match parse_client(raw) {
        Ok((_, msg)) => msg,
        Err(err) => {
            let code = if err.contains("PROTOCOL_VERSION") {
                "PROTOCOL_VERSION"
            } else {
                "BAD_MESSAGE"
            };
            let _ = socket
                .send(Message::Text(
                    encode_server(&ServerMessage::Error {
                        code: code.into(),
                        message: err,
                    })
                    .into(),
                ))
                .await;
            // Any unparseable frame (bad JSON, unknown type, version
            // mismatch) closes just this connection.
            return false;
        }
    };

    let Some(pool) = &state.pool else {
        return true;
    };

    match parsed {
        ClientMessage::Ping => {
            // Protocol-level ping: answer with the protocol's Pong message.
            let _ = socket
                .send(Message::Text(encode_server(&ServerMessage::Pong).into()))
                .await;
        }
        ClientMessage::SendMessage {
            channel_id,
            content,
            client_msg_id,
        } => {
            // Cap raised from 4000 for E2EE: an envelope map carries one
            // sealed copy per channel member, so legitimate content is
            // several times larger than the plaintext it wraps. The WS
            // frame limit (64 KiB) still bounds absolute size.
            if content.chars().count() > 16_000 {
                let _ = socket
                    .send(Message::Text(
                        encode_server(&ServerMessage::Error {
                            code: "MESSAGE_TOO_LONG".into(),
                            message: "content exceeds 16000 characters".into(),
                        })
                        .into(),
                    ))
                    .await;
                return true;
            }
            match persist_and_broadcast(pool, state, user, channel_id, &content, &client_msg_id)
                .await
            {
                Ok(()) => {}
                Err((code, message)) => {
                    let _ = socket
                        .send(Message::Text(
                            encode_server(&ServerMessage::Error { code, message }).into(),
                        ))
                        .await;
                }
            }
        }
        ClientMessage::Read {
            channel_id,
            last_read_message_id,
        } => {
            let result = sqlx::query(
                "INSERT INTO read_states (user_id, channel_id, last_read_message_id) \
                 VALUES (?, ?, ?) \
                 ON DUPLICATE KEY UPDATE last_read_message_id = GREATEST(last_read_message_id, ?)",
            )
            .bind(user.id)
            .bind(channel_id)
            .bind(last_read_message_id)
            .bind(last_read_message_id)
            .execute(pool)
            .await;
            if let Err(err) = result {
                tracing::warn!("read-state upsert failed: {err}");
            }
        }
        ClientMessage::Typing { channel_id } => {
            for member in channel_member_ids(pool, channel_id)
                .await
                .unwrap_or_default()
            {
                if member != user.id {
                    state.registry.send_to(
                        member,
                        ServerMessage::Typing {
                            user_id: user.id,
                            channel_id,
                        },
                    );
                }
            }
        }
        ClientMessage::Logout => {
            // Session invalidation over WS needs the token; clients use HTTP logout.
        }
        ClientMessage::Register { .. } | ClientMessage::Login { .. } => {
            // Auth happens over HTTP; ignore if sent here.
        }
    }
    true
}

async fn persist_and_broadcast(
    pool: &sqlx::MySqlPool,
    state: &AppState,
    user: &UserPublic,
    channel_id: i64,
    content: &str,
    client_msg_id: &str,
) -> Result<(), (String, String)> {
    let members = channel_member_ids(pool, channel_id)
        .await
        .map_err(internal_error)?;
    if !members.contains(&user.id) {
        return Err((
            "NOT_MEMBER".into(),
            "you are not a member of this channel's guild".into(),
        ));
    }

    // Idempotent retry: same (channel, client_msg_id) never inserts twice.
    #[derive(sqlx::FromRow)]
    struct IdRow {
        #[allow(dead_code)]
        id: i64,
    }
    if let Some(existing) = sqlx::query_as::<_, IdRow>(
        "SELECT id FROM messages WHERE channel_id = ? AND client_msg_id = ? LIMIT 1",
    )
    .bind(channel_id)
    .bind(client_msg_id)
    .fetch_optional(pool)
    .await
    .map_err(internal_error)?
    {
        state.registry.send_to(
            user.id,
            ServerMessage::MessageAck {
                client_msg_id: client_msg_id.into(),
            },
        );
        let _ = existing;
        return Ok(());
    }

    let result = sqlx::query(
        "INSERT INTO messages (channel_id, author_id, content, client_msg_id) VALUES (?, ?, ?, ?)",
    )
    .bind(channel_id)
    .bind(user.id)
    .bind(content)
    .bind(client_msg_id)
    .execute(pool)
    .await
    .map_err(internal_error)?;

    let msg = ServerMessage::Message {
        id: result.last_insert_id() as i64,
        channel_id,
        author: user.clone(),
        content: content.to_string(),
        created_at: chrono::Utc::now().to_rfc3339(),
        client_msg_id: Some(client_msg_id.to_string()),
    };
    state.registry.broadcast_to_users(&members, msg.clone());
    state.registry.send_to(
        user.id,
        ServerMessage::MessageAck {
            client_msg_id: client_msg_id.into(),
        },
    );
    Ok(())
}

fn internal_error(err: sqlx::Error) -> (String, String) {
    tracing::error!("database error: {err}");
    ("INTERNAL".into(), "internal error".into())
}

pub async fn channel_member_ids(
    pool: &sqlx::MySqlPool,
    channel_id: i64,
) -> Result<Vec<i64>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct MemberRow {
        user_id: i64,
    }
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT gm.user_id FROM guild_memberships gm \
         JOIN channels c ON c.guild_id = gm.guild_id \
         WHERE c.id = ?",
    )
    .bind(channel_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| r.user_id).collect())
}
