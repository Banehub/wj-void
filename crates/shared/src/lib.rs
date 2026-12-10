//! Shared protocol types between The Void client and server.

pub mod envelope;
pub mod messages;

pub use envelope::{
    check_version, encode_client, encode_server, parse_client, parse_server,
    HEARTBEAT_INTERVAL_SECS, PROTOCOL_VERSION,
};
pub use messages::{ChannelInfo, ClientMessage, GuildInfo, ServerMessage, UserPublic};
