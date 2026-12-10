use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMessage {
    Register {
        username: String,
        password: String,
    },
    Login {
        username: String,
        password: String,
    },
    Logout,
    SendMessage {
        channel_id: i64,
        content: String,
        client_msg_id: String,
    },
    Read {
        channel_id: i64,
        last_read_message_id: i64,
    },
    Typing {
        channel_id: i64,
    },
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMessage {
    Ready {
        user: UserPublic,
        guilds: Vec<GuildInfo>,
    },
    Message {
        id: i64,
        channel_id: i64,
        author: UserPublic,
        content: String,
        created_at: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_msg_id: Option<String>,
    },
    MessageAck {
        client_msg_id: String,
    },
    Typing {
        user_id: i64,
        channel_id: i64,
    },
    Pong,
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPublic {
    pub id: i64,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// One channel member as returned by `GET /api/members`: enough for
/// senders to seal messages to them. `public_key` is base64 X25519, or
/// null while the member has not published a key yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberKey {
    pub user_id: i64,
    pub username: String,
    #[serde(default)]
    pub public_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildInfo {
    pub id: i64,
    pub name: String,
    pub channels: Vec<ChannelInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub id: i64,
    pub name: String,
    pub kind: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user() -> UserPublic {
        UserPublic {
            id: 3,
            username: "john".into(),
            avatar_url: None,
        }
    }

    fn all_client_variants() -> Vec<ClientMessage> {
        vec![
            ClientMessage::Register {
                username: "john".into(),
                password: "hunter2hunter2".into(),
            },
            ClientMessage::Login {
                username: "john".into(),
                password: "hunter2hunter2".into(),
            },
            ClientMessage::Logout,
            ClientMessage::SendMessage {
                channel_id: 7,
                content: "hey".into(),
                client_msg_id: "abc".into(),
            },
            ClientMessage::Read {
                channel_id: 7,
                last_read_message_id: 42,
            },
            ClientMessage::Typing { channel_id: 7 },
            ClientMessage::Ping,
        ]
    }

    fn all_server_variants() -> Vec<ServerMessage> {
        vec![
            ServerMessage::Ready {
                user: user(),
                guilds: vec![GuildInfo {
                    id: 1,
                    name: "Welcome".into(),
                    channels: vec![ChannelInfo {
                        id: 7,
                        name: "general".into(),
                        kind: "text".into(),
                    }],
                }],
            },
            ServerMessage::Message {
                id: 11,
                channel_id: 7,
                author: user(),
                content: "hey".into(),
                created_at: "2026-12-10T00:00:00Z".into(),
                client_msg_id: Some("abc".into()),
            },
            ServerMessage::MessageAck {
                client_msg_id: "abc".into(),
            },
            ServerMessage::Typing {
                user_id: 3,
                channel_id: 7,
            },
            ServerMessage::Pong,
            ServerMessage::Error {
                code: "BAD_MESSAGE".into(),
                message: "could not parse".into(),
            },
        ]
    }

    #[test]
    fn every_client_variant_round_trips() {
        for msg in all_client_variants() {
            let json = serde_json::to_string(&msg).expect("serialize");
            let back: ClientMessage = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(msg, back, "round trip failed for {msg:?} via {json}");
        }
    }

    #[test]
    fn every_server_variant_round_trips() {
        for msg in all_server_variants() {
            let json = serde_json::to_string(&msg).expect("serialize");
            let back: ServerMessage = serde_json::from_str(&json).expect("deserialize");
            assert_eq!(msg, back, "round trip failed for {msg:?} via {json}");
        }
    }
}
